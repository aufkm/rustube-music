package dev.rustube.music

import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.security.MessageDigest
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.TimeUnit

data class Track(
    val id: String,
    val title: String,
    val artist: String,
    val dur: Int, // секунды, 0 — неизвестно
    val thumb: String,
    val liked: Boolean = false, // отмечен «Нравится» в аккаунте
)

/** Строка списка на любой странице. */
sealed interface Row {
    data class Header(val title: String) : Row
    data class Song(val track: Track) : Row

    /** Ссылка на плейлист, альбом, исполнителя. */
    data class Link(val id: String, val title: String, val sub: String, val thumb: String) : Row

    /** Действие по нажатию: `id` вида `save:<id плейлиста>` / `unsave:<id плейлиста>`. */
    data class Action(val id: String, val title: String, val sub: String) : Row
    data object Login : Row
}

class Auth(val cookie: String, val sapisid: String)

/** Аудиопоток трека: прямой адрес, размер в байтах и точная длительность. */
class Stream(val url: String, val length: Long, val seconds: Int, val webm: Boolean, val at: Long)

// ---------- разбор JSON ----------

/** Значение по цепочке ключей и индексов; null, если по дороге чего-то нет. */
fun Any?.at(vararg path: Any): Any? {
    var v = this
    for (p in path) {
        v = when {
            v is JSONObject && p is String -> v.opt(p)
            v is JSONArray && p is Int -> v.opt(p)
            else -> return null
        }
    }
    return if (v == JSONObject.NULL) null else v
}

fun Any?.str(vararg path: Any): String? = at(*path) as? String

/**
 * Собирает все значения с ключом `key` на любой глубине: так разбор не ломается,
 * когда YouTube перекладывает блоки ответа с места на место.
 */
fun collect(v: Any?, key: String, out: MutableList<Any>) {
    when (v) {
        is JSONObject -> for (k in v.keys()) {
            val value = v.opt(k)
            if (k == key) {
                if (value != null && value != JSONObject.NULL) out.add(value)
            } else {
                collect(value, key, out)
            }
        }
        is JSONArray -> for (i in 0 until v.length()) collect(v.opt(i), key, out)
    }
}

fun runsText(v: Any?): String {
    val runs = v.at("runs") as? JSONArray ?: return ""
    return (0 until runs.length()).joinToString("") { runs.opt(it).str("text") ?: "" }
}

fun parseDur(s: String): Int? {
    if (!s.contains(':')) return null
    var total = 0
    for (part in s.trim().split(':')) total = total * 60 + (part.toIntOrNull()?.takeIf { it >= 0 } ?: return null)
    return total
}

/** Обложка элемента в размере 120 px; запасной вариант — кадр видео. */
fun thumbOf(item: Any?, id: String): String {
    val found = ArrayList<Any>()
    collect(item, "thumbnails", found)
    val list = found.firstOrNull() as? JSONArray
    val url = list?.opt(list.length() - 1).str("url")
    return when {
        url != null -> url.lastIndexOf("=w").let { if (it >= 0) url.substring(0, it) + "=w120-h120-l90-rj" else url }
        id.isEmpty() -> ""
        else -> "https://i.ytimg.com/vi/$id/mqdefault.jpg"
    }
}

/** Та же обложка крупно — для страницы трека. */
fun bigThumb(thumb: String): String = thumb.replace("=w120-h120-", "=w544-h544-").replace("/mqdefault.jpg", "/hqdefault.jpg")

fun isLiked(item: Any?): Boolean {
    val found = ArrayList<Any>()
    collect(item, "likeStatus", found)
    return found.any { it == "LIKE" }
}

/** Строка-список: трек либо ссылка (например, исполнитель в медиатеке). */
fun listItem(r: Any?): Row? {
    fun col(i: Int) = runsText(r.at("flexColumns", i, "musicResponsiveListItemFlexColumnRenderer", "text"))
    // Вторая колонка: «Исполнитель • Альбом • 4:09» либо просто исполнитель.
    val info = col(1)
    val id = r.str("playlistItemData", "videoId")
    if (id == null) {
        val browse = r.str("navigationEndpoint", "browseEndpoint", "browseId") ?: return null
        return Row.Link(browse, col(0), info, thumbOf(r, ""))
    }
    val parts = info.split(" • ")
    val fixed = runsText(r.at("fixedColumns", 0, "musicResponsiveListItemFixedColumnRenderer", "text"))
    val dur = parseDur(fixed) ?: parts.asReversed().firstNotNullOfOrNull { parseDur(it) } ?: 0
    return Row.Song(Track(id, col(0), parts.firstOrNull() ?: "", dur, thumbOf(r, id), isLiked(r)))
}

/** Плитка: плейлист, альбом, исполнитель или отдельный трек. */
fun tile(r: Any?): Row? {
    val title = runsText(r.at("title"))
    val sub = runsText(r.at("subtitle"))
    val nav = r.at("navigationEndpoint")
    nav.str("browseEndpoint", "browseId")?.let { return Row.Link(it, title, sub, thumbOf(r, "")) }
    nav.str("watchEndpoint", "videoId")?.let { return Row.Song(Track(it, title, sub, 0, thumbOf(r, it), isLiked(r))) }
    val list = nav.str("watchPlaylistEndpoint", "playlistId") ?: return null
    return Row.Link("VL$list", title, sub, thumbOf(r, ""))
}

/** Обходит ответ в порядке следования блоков и превращает его в плоский список строк. */
fun walk(v: Any?, rows: MutableList<Row>) {
    when (v) {
        is JSONObject -> for (k in v.keys()) {
            val value = v.opt(k)
            when (k) {
                "musicCarouselShelfRenderer", "musicShelfRenderer" -> {
                    val titles = ArrayList<Any>()
                    collect(value.at("header"), "title", titles)
                    val title = titles.firstOrNull()?.let { runsText(it) } ?: runsText(value.at("title"))
                    if (title.isNotEmpty()) rows.add(Row.Header(title))
                    walk(value.at("contents"), rows)
                }
                "musicResponsiveListItemRenderer" -> listItem(value)?.let { rows.add(it) }
                "musicTwoRowItemRenderer" -> tile(value)?.let { rows.add(it) }
                else -> walk(value, rows)
            }
        }
        is JSONArray -> for (i in 0 until v.length()) walk(v.opt(i), rows)
    }
}

fun continuation(v: Any?): String? {
    val commands = ArrayList<Any>()
    collect(v, "continuationCommand", commands)
    commands.firstOrNull().str("token")?.let { return it }
    val old = ArrayList<Any>()
    collect(v, "nextContinuationData", old)
    return old.firstOrNull().str("continuation")
}

// ---------- фон в цветах обложки ----------

const val WASH_SIDE = 5

/**
 * Сжимает картинку (`pixels` — ARGB построчно, `width` × `height`) до `side` × `side` точек,
 * усредняя цвет каждой клетки. Растянутые на экран, эти точки дают плавный перелив цветов
 * обложки, в котором самой картинки уже не узнать.
 */
fun washColors(pixels: IntArray, width: Int, height: Int, side: Int): IntArray {
    val out = IntArray(side * side)
    if (width <= 0 || height <= 0 || pixels.size < width * height) return out
    for (cy in 0 until side) for (cx in 0 until side) {
        val (x0, y0) = cx * width / side to cy * height / side
        val x1 = maxOf(x0 + 1, (cx + 1) * width / side).coerceAtMost(width)
        val y1 = maxOf(y0 + 1, (cy + 1) * height / side).coerceAtMost(height)
        var r = 0L
        var g = 0L
        var b = 0L
        for (y in minOf(y0, height - 1) until y1) for (x in minOf(x0, width - 1) until x1) {
            val p = pixels[y * width + x]
            r += p shr 16 and 0xFF
            g += p shr 8 and 0xFF
            b += p and 0xFF
        }
        val n = maxOf(1, (y1 - minOf(y0, height - 1)) * (x1 - minOf(x0, width - 1)))
        out[cy * side + cx] = (0xFF shl 24) or ((r / n).toInt() shl 16) or ((g / n).toInt() shl 8) or (b / n).toInt()
    }
    return out
}

const val WASH_SMOOTH = 40

/**
 * Растягивает сетку `side` × `side` до `out` × `out` и размывает её: при растяжении на экран
 * нескольких точек напрямую между ними видны прямые границы-полосы, после размытия — нет.
 */
fun smoothWash(cells: IntArray, side: Int, out: Int): IntArray {
    // Три канала отдельно, в числах с плавающей точкой.
    val channels = Array(3) { c -> FloatArray(out * out) }
    for (y in 0 until out) for (x in 0 until out) {
        // Центры исходных клеток лежат на (i + 0.5) / side.
        val fx = ((x + 0.5f) * side / out - 0.5f).coerceIn(0f, side - 1f)
        val fy = ((y + 0.5f) * side / out - 0.5f).coerceIn(0f, side - 1f)
        val (x0, y0) = fx.toInt() to fy.toInt()
        val (x1, y1) = minOf(x0 + 1, side - 1) to minOf(y0 + 1, side - 1)
        val (tx, ty) = fx - x0 to fy - y0
        for (c in 0 until 3) {
            val shift = 16 - c * 8
            fun at(cx: Int, cy: Int) = (cells[cy * side + cx] shr shift and 0xFF).toFloat()
            val top = at(x0, y0) * (1 - tx) + at(x1, y0) * tx
            val bottom = at(x0, y1) * (1 - tx) + at(x1, y1) * tx
            channels[c][y * out + x] = top * (1 - ty) + bottom * ty
        }
    }
    // Три прохода усреднения по соседям почти неотличимы от гауссова размытия.
    val radius = maxOf(1, out / side / 2)
    val line = FloatArray(out)
    for (channel in channels) repeat(3) {
        for (pass in 0..1) for (i in 0 until out) {
            for (j in 0 until out) line[j] = if (pass == 0) channel[i * out + j] else channel[j * out + i]
            for (j in 0 until out) {
                var sum = 0f
                for (k in j - radius..j + radius) sum += line[k.coerceIn(0, out - 1)]
                val v = sum / (2 * radius + 1)
                if (pass == 0) channel[i * out + j] = v else channel[j * out + i] = v
            }
        }
    }
    return IntArray(out * out) { i ->
        fun c(n: Int) = Math.round(channels[n][i]).coerceIn(0, 255)
        (0xFF shl 24) or (c(0) shl 16) or (c(1) shl 8) or c(2)
    }
}

// ---------- текст песни ----------

/** Строка текста: с какой миллисекунды она звучит (у текста без таймингов — 0) и сама строка. */
data class LyricLine(val at: Long, val text: String)

/** `synced` — у строк есть время: текст подсвечивается и прокручивается вслед за песней. */
class Lyrics(val lines: List<LyricLine>, val synced: Boolean)

fun plainLines(text: String): List<LyricLine> = if (text.isBlank()) emptyList() else text.trim().lines().map { LyricLine(0, it.trim()) }

/** Строки из ответа мобильного клиента; с таймингами — только если время есть у каждой. */
fun timedLines(page: Any?): Lyrics? {
    val found = ArrayList<Any>()
    collect(page, "timedLyricsData", found)
    val data = found.firstOrNull() as? JSONArray ?: return null
    var synced = true
    val lines = (0 until data.length()).mapNotNull { i ->
        val line = data.opt(i)
        val text = line.str("lyricLine")?.trim() ?: return@mapNotNull null
        val ms = line.at("cueRange", "startTimeMilliseconds")?.toString()?.toDoubleOrNull()
        if (ms == null) synced = false
        LyricLine(ms?.toLong() ?: 0, text)
    }
    return if (lines.isEmpty()) null else Lyrics(lines, synced)
}

private val LRC_TIME = Regex("""^\[(\d+):(\d+(?:\.\d+)?)]\s*""")

/** Текст в формате LRC: `[01:02.50] строка`. Пустая строка — проигрыш. */
fun parseLrc(text: String): List<LyricLine> {
    val lines = ArrayList<LyricLine>()
    for (raw in text.lines()) {
        var rest = raw.trim()
        val times = ArrayList<Long>()
        while (true) {
            // Служебные метки вроде [ar:Исполнитель] под образец времени не подходят.
            val tag = LRC_TIME.find(rest) ?: break
            times.add(tag.groupValues[1].toLong() * 60_000 + Math.round(tag.groupValues[2].toDouble() * 1000))
            rest = rest.substring(tag.value.length)
        }
        for (at in times) lines.add(LyricLine(at, rest.trim().ifEmpty { "♪" }))
    }
    return lines.sortedBy { it.at }
}

private val BRACKETS = Regex("""\([^)]*\)|\[[^\]]*]""")
private val TITLE_NOISE = listOf("official", "video", "audio", "lyric", "visualizer", "remaster", "клип", "видео", "текст")

/** Название без пометок вроде «(Official Video)» — в базах текстов их нет. */
fun cleanTitle(title: String): String =
    BRACKETS.replace(title) { m -> if (TITLE_NOISE.any { m.value.lowercase().contains(it) }) "" else m.value }
        .split(Regex("\\s+")).filter { it.isNotEmpty() }.joinToString(" ")

/**
 * Из найденных в LRCLIB записей — текст той, что совпадает с треком по длительности:
 * с таймингами (первое значение) либо, если таких нет, обычный (второе).
 */
fun pickLrclib(found: JSONArray, dur: Int): Pair<List<LyricLine>?, List<LyricLine>?> {
    val fits = (0 until found.length()).mapNotNull { found.opt(it) as? JSONObject }
        .filter { Math.abs(it.optDouble("duration", 0.0) - dur) <= 2.0 }
    fun text(key: String, parse: (String) -> List<LyricLine>) =
        fits.mapNotNull { it.str(key) }.map(parse).firstOrNull { it.isNotEmpty() }
    return text("syncedLyrics", ::parseLrc) to text("plainLyrics", ::plainLines)
}

/** Плейлисты, альбомы и «мои треки» — страницы, которые играются целиком и по порядку. */
fun isCollection(id: String) = id.startsWith("VL") || id.startsWith("MPREb") || id == "FEmusic_liked_videos"

fun sha1Hex(s: String): String =
    MessageDigest.getInstance("SHA-1").digest(s.toByteArray()).joinToString("") { "%02x".format(it) }

// ---------- сеть ----------

/** Неофициальный API YouTube Music (InnerTube) и получение аудиопотока. */
object Api {
    const val ORIGIN = "https://music.youtube.com"
    const val QUALITY_NORMAL = 0 // AAC 128 кбит/с
    const val QUALITY_LOW = 1 // HE-AAC 48 кбит/с
    const val QUALITY_HIGH = 2 // Opus ~160 кбит/с

    // Клиент, которому YouTube отдаёт прямые адреса полных аудиофайлов — в том числе музыкальных треков.
    private const val PLAYER_VERSION = "1.02"
    const val PLAYER_UA = "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15"
    private const val CHUNK = 1L shl 20 // без диапазона YouTube отдаёт файл со скоростью воспроизведения

    private val JSON = "application/json".toMediaType()

    val http: OkHttpClient = OkHttpClient.Builder()
        .connectTimeout(15, TimeUnit.SECONDS)
        .readTimeout(30, TimeUnit.SECONDS)
        .build()

    @Volatile var auth: Auth? = null
    @Volatile var russian = false
    @Volatile var quality = QUALITY_NORMAL

    val loggedIn get() = auth != null

    private fun post(url: String, body: JSONObject, headers: Map<String, String>): JSONObject? = try {
        val request = Request.Builder().url(url).post(body.toString().toRequestBody(JSON))
        headers.forEach { (k, v) -> request.header(k, v) }
        http.newCall(request.build()).execute().use { r -> r.body.string().takeIf { it.isNotEmpty() }?.let { JSONObject(it) } }
    } catch (_: Exception) {
        null
    }

    /**
     * Запрос к API YouTube Music. Данные сессии прикладываются только здесь —
     * то есть уходят исключительно на music.youtube.com по HTTPS и никуда больше.
     */
    fun innertube(endpoint: String, body: JSONObject): JSONObject? {
        body.put(
            "context",
            JSONObject().put(
                "client",
                JSONObject().put("clientName", "WEB_REMIX").put("clientVersion", "1.20251201.01.00").put("hl", if (russian) "ru" else "en"),
            ),
        )
        val headers = HashMap<String, String>()
        headers["Origin"] = ORIGIN
        auth?.let { a ->
            val ts = System.currentTimeMillis() / 1000
            headers["Cookie"] = a.cookie
            headers["Authorization"] = "SAPISIDHASH ${ts}_${sha1Hex("$ts ${a.sapisid} $ORIGIN")}"
            headers["X-Goog-AuthUser"] = "0"
            headers["X-Origin"] = ORIGIN
        }
        return post("$ORIGIN/youtubei/v1/$endpoint?prettyPrint=false", body, headers)
    }

    /** Любая страница: главная, медиатека, плейлист, альбом, исполнитель. Строки и метка продолжения. */
    fun browse(id: String): Pair<List<Row>, String?>? {
        val resp = innertube("browse", JSONObject().put("browseId", id)) ?: return null
        val rows = ArrayList<Row>()
        walk(resp, rows)
        return rows to (if (isCollection(id)) continuation(resp) else null)
    }

    /** Следующая порция длинного плейлиста. */
    fun browseMore(token: String): Pair<List<Row>, String?>? {
        val resp = innertube("browse", JSONObject().put("continuation", token)) ?: return null
        val rows = ArrayList<Row>()
        walk(resp, rows)
        return rows to continuation(resp)
    }

    /** Поиск треков. */
    fun search(query: String): List<Row>? {
        // params — фильтр «только композиции».
        val resp = innertube("search", JSONObject().put("query", query).put("params", "EgWKAQIIAWoMEA4QChADEAQQCRAF")) ?: return null
        val items = ArrayList<Any>()
        collect(resp, "musicResponsiveListItemRenderer", items)
        return items.mapNotNull { listItem(it) }.filterIsInstance<Row.Song>()
    }

    /** «Радио» по треку: похожая музыка, как автоочередь в YouTube Music. */
    fun radio(id: String): List<Track>? {
        val body = JSONObject().put("videoId", id).put("playlistId", "RDAMVM$id").put("isAudioOnly", true)
            .put("enablePersistentPlaylistPanel", true).put("tunerSettingValue", "AUTOMIX_SETTING_NORMAL")
        val resp = innertube("next", body) ?: return null
        val items = ArrayList<Any>()
        collect(resp, "playlistPanelVideoRenderer", items)
        return items.mapNotNull { p ->
            val video = p.str("videoId") ?: return@mapNotNull null
            Track(
                video, runsText(p.at("title")), p.str("shortBylineText", "runs", 0, "text") ?: "",
                parseDur(runsText(p.at("lengthText"))) ?: 0, thumbOf(p, video), isLiked(p),
            )
        }
    }

    private fun get(url: String, headers: Map<String, String>): String? = try {
        val request = Request.Builder().url(url)
        headers.forEach { (k, v) -> request.header(k, v) }
        http.newCall(request.build()).execute().use { r -> if (r.isSuccessful) r.body.string() else null }
    } catch (_: Exception) {
        null
    }

    private const val MUSIC_APP_UA = "com.google.android.apps.youtube.music/7.21.50 (Linux; U; Android 14) gzip"

    /**
     * Текст песни. Построчные тайминги YouTube отдаёт только мобильному приложению и не для всех
     * треков; если их нет, тайминги ищутся в открытой базе LRCLIB (по названию, исполнителю и
     * длительности — туда уходят только они, без данных сессии). Иначе — текст без таймингов.
     */
    fun lyrics(track: Track): Lyrics? {
        var plain: List<LyricLine>? = null
        val page = lyricsPage(track.id)
        if (page != null) {
            val mobile = mobileLyrics(page)?.let { timedLines(it) }
            if (mobile != null && mobile.synced) return mobile
            plain = mobile?.lines ?: webLyrics(page)
        }
        val (synced, other) = lrclib(track.title, track.artist, track.dur)
        if (synced != null) return Lyrics(synced, true)
        return (plain ?: other)?.let { Lyrics(it, false) }
    }

    /** Адрес страницы с текстом (`MPLY…`) для трека. */
    private fun lyricsPage(id: String): String? {
        val resp = innertube("next", JSONObject().put("videoId", id)) ?: return null
        val ids = ArrayList<Any>()
        collect(resp, "browseId", ids)
        return ids.filterIsInstance<String>().firstOrNull { it.startsWith("MPLY") }
    }

    /** Страница текста глазами мобильного приложения: в ней есть время каждой строки. Без данных сессии. */
    private fun mobileLyrics(page: String): JSONObject? {
        val client = JSONObject().put("clientName", "ANDROID_MUSIC").put("clientVersion", "7.21.50").put("hl", "en")
        val body = JSONObject().put("context", JSONObject().put("client", client)).put("browseId", page)
        return post("$ORIGIN/youtubei/v1/browse?prettyPrint=false", body, mapOf("User-Agent" to MUSIC_APP_UA))
    }

    /** Текст без таймингов — как его показывает сайт. */
    private fun webLyrics(page: String): List<LyricLine>? {
        val body = innertube("browse", JSONObject().put("browseId", page)) ?: return null
        val shelves = ArrayList<Any>()
        collect(body, "musicDescriptionShelfRenderer", shelves)
        return plainLines(runsText(shelves.firstOrNull().at("description"))).takeIf { it.isNotEmpty() }
    }

    /**
     * Текст из открытой базы LRCLIB: с таймингами (первое значение) либо обычный (второе).
     * Без длительности не ищем: по ней отличается нужная запись.
     */
    private fun lrclib(title: String, artist: String, dur: Int): Pair<List<LyricLine>?, List<LyricLine>?> {
        val name = cleanTitle(title)
        if (dur <= 0 || name.isEmpty()) return null to null
        fun enc(s: String) = java.net.URLEncoder.encode(s, "UTF-8").replace("+", "%20")
        // Сначала исполнитель как есть, затем только первый из перечисленных.
        var plain: List<LyricLine>? = null
        for (who in listOf(artist.trim(), artist.split(',', '&').first().trim()).distinct()) {
            val text = get("https://lrclib.net/api/search?track_name=${enc(name)}&artist_name=${enc(who)}", mapOf("User-Agent" to "RusTube Music ${BuildInfo.VERSION}"))
            val found = try {
                JSONArray(text ?: continue)
            } catch (_: Exception) {
                continue
            }
            val (synced, other) = pickLrclib(found, dur)
            if (synced != null) return synced to null
            plain = plain ?: other
        }
        return null to plain
    }

    /** Поставить или снять «Нравится». */
    fun like(id: String, on: Boolean): Boolean {
        val resp = innertube(if (on) "like/like" else "like/removelike", JSONObject().put("target", JSONObject().put("videoId", id)))
        return resp != null && !resp.has("error")
    }

    // ---------- аудиопоток ----------

    private val streams = ConcurrentHashMap<String, Stream>()

    fun forget(id: String) {
        streams.keys.removeAll { it.startsWith("$id/") }
    }

    @Volatile private var visitor: String? = null
    @Volatile private var visitorVerified = false
    private val visitorLock = Any()

    /**
     * Метка посетителя: без неё YouTube отвечает на запрос потока «подтвердите, что вы не бот».
     * Берётся со страницы music.youtube.com; данные сессии при этом не передаются.
     */
    private fun visitorData(fresh: Boolean): String? {
        if (!fresh) visitor?.let { return it }
        visitorVerified = false
        val html = try {
            val request = Request.Builder().url("$ORIGIN/").header("User-Agent", PLAYER_UA).header("Accept-Language", "en-us,en;q=0.5").build()
            http.newCall(request).execute().use { it.body.string() }
        } catch (_: Exception) {
            return null
        }
        val found = Regex("\"VISITOR_DATA\":\"([^\"]+)\"").find(html)?.groupValues?.get(1)
        return found?.also { visitor = it }
    }

    /** Поток отдал отказ посреди файла: эта метка посетителя больше не годится. */
    fun distrust(id: String) {
        forget(id)
        visitorVerified = false
        visitor = null
    }

    private fun player(id: String, visitor: String): JSONObject? {
        val client = JSONObject().put("clientName", "VISIONOS").put("clientVersion", PLAYER_VERSION)
            .put("deviceMake", "Apple").put("deviceModel", "RealityDevice17,1").put("userAgent", PLAYER_UA)
            .put("osName", "visionOS").put("osVersion", "26.5.23O471").put("hl", "en")
            .put("timeZone", "UTC").put("utcOffsetMinutes", 0)
        val body = JSONObject().put("context", JSONObject().put("client", client)).put("videoId", id)
            .put("playbackContext", JSONObject().put("contentPlaybackContext", JSONObject().put("html5Preference", "HTML5_PREF_WANTS")))
            .put("contentCheckOk", true).put("racyCheckOk", true)
        val headers = mapOf(
            "User-Agent" to PLAYER_UA, "X-Youtube-Client-Name" to "101", "X-Youtube-Client-Version" to PLAYER_VERSION,
            "Origin" to "https://www.youtube.com", "X-Goog-Visitor-Id" to visitor,
        )
        return post("https://www.youtube.com/youtubei/v1/player?prettyPrint=false", body, headers)
    }

    private class Resolved(val stream: Stream?, val retry: Boolean)

    /** Один запрос потока. `retry` — отказ похож на недоверие к метке посетителя, а не к треку. */
    private fun resolve(id: String, quality: Int, visitor: String): Resolved {
        val resp = player(id, visitor) ?: return Resolved(null, false)
        val formats = resp.at("streamingData", "adaptiveFormats") as? JSONArray
        if (formats == null) {
            val reason = resp.str("playabilityStatus", "reason") ?: ""
            return Resolved(null, reason.contains("bot", ignoreCase = true))
        }
        // Нужного качества может не быть — тогда обычное.
        val wanted = when (quality) {
            QUALITY_LOW -> intArrayOf(139, 140)
            QUALITY_HIGH -> intArrayOf(251, 140)
            else -> intArrayOf(140, 251)
        }
        for (itag in wanted) {
            for (i in 0 until formats.length()) {
                val f = formats.opt(i) as? JSONObject ?: continue
                val url = f.optString("url")
                if (f.optInt("itag") != itag || url.isEmpty()) continue
                val seconds = resp.str("videoDetails", "lengthSeconds")?.toIntOrNull() ?: 0
                val length = f.optString("contentLength").toLongOrNull() ?: 0L
                return Resolved(Stream(url, length, seconds, itag == 251, System.currentTimeMillis()), false)
            }
        }
        return Resolved(null, false)
    }

    /**
     * Части гостевых сессий YouTube отдаёт только начало файла, а дальше отвечает отказом.
     * Проверяем это один раз на сессию: просим последние байты файла.
     */
    private fun servesWholeFile(stream: Stream): Boolean {
        if (stream.length < 4) return true
        return try {
            val request = Request.Builder().url(stream.url).header("User-Agent", PLAYER_UA)
                .header("Range", "bytes=${stream.length - 2}-${stream.length - 1}").build()
            http.newCall(request).execute().use { it.isSuccessful }
        } catch (_: Exception) {
            true // нет связи — это не вина сессии
        }
    }

    /** Прямой адрес аудио. Адреса живут несколько часов, поэтому запоминаются на время. */
    fun stream(id: String, quality: Int = this.quality): Stream? {
        val key = "$id/$quality"
        streams[key]?.let { if (System.currentTimeMillis() - it.at < 3 * 3600_000L) return it }
        var needFresh = false
        if (visitorVerified) {
            val known = visitor
            if (known != null) {
                val r = resolve(id, quality, known)
                if (r.stream != null) return r.stream.also { streams[key] = it }
                if (!r.retry) return null
                needFresh = true
            }
        }
        // Метка посетителя ещё не проверена (или перестала работать): подбираем годную, по одному потоку за раз.
        synchronized(visitorLock) {
            for (attempt in 0 until 4) {
                val v = visitorData(needFresh)
                needFresh = true
                val r = resolve(id, quality, v ?: continue)
                val s = r.stream
                if (s == null) {
                    if (r.retry) continue
                    return null
                }
                if (visitorVerified || servesWholeFile(s)) {
                    visitorVerified = true
                    return s.also { streams[key] = it }
                }
            }
        }
        return null
    }

    /** Открыть кусок потока начиная с `from`. Возвращает ответ; закрывать — вызывающему. */
    fun openRange(stream: Stream, from: Long): okhttp3.Response {
        val to = if (stream.length > 0) minOf(from + CHUNK, stream.length) - 1 else from + CHUNK - 1
        val request = Request.Builder().url(stream.url).header("User-Agent", PLAYER_UA).header("Range", "bytes=$from-$to").build()
        return http.newCall(request).execute()
    }

    /** Скачать трек целиком в файл. Возвращает поток (в нём точная длительность) или null. */
    fun download(id: String, dest: (Stream) -> File, cancelled: () -> Boolean = { false }): Stream? {
        // Разовый сбой сети или устаревший адрес — не повод терять трек: пробуем до трёх раз.
        repeat(3) { attempt ->
            if (attempt > 0) Thread.sleep(700L * attempt)
            if (cancelled()) return null
            downloadOnce(id, dest, cancelled)?.let { return it }
        }
        return null
    }

    private fun downloadOnce(id: String, dest: (Stream) -> File, cancelled: () -> Boolean): Stream? {
        val stream = stream(id) ?: return null
        val file = dest(stream)
        val partial = File(file.path + ".download")
        try {
            partial.parentFile?.mkdirs()
            var pos = 0L
            partial.outputStream().use { out ->
                while (true) {
                    if (cancelled()) throw java.io.IOException("cancelled")
                    val n = openRange(stream, pos).use { r ->
                        when {
                            r.code == 416 -> 0L
                            !r.isSuccessful -> throw java.io.IOException("HTTP ${r.code}")
                            else -> r.body.byteStream().copyTo(out)
                        }
                    }
                    pos += n
                    if (n < CHUNK || (stream.length > 0 && pos >= stream.length)) break
                }
            }
            if (pos < 64 * 1024 || !partial.renameTo(file)) {
                partial.delete()
                return null
            }
            return stream
        } catch (e: Exception) {
            System.err.println("RusTube download $id: $e")
            partial.delete()
            if (e.message == "HTTP 403") distrust(id) else forget(id)
            return null
        }
    }

    /** Скачать небольшой файл (обложку). Без данных сессии. */
    fun fetch(url: String): ByteArray? = try {
        http.newCall(Request.Builder().url(url).build()).execute().use { r -> if (r.isSuccessful) r.body.bytes().takeIf { it.isNotEmpty() } else null }
    } catch (_: Exception) {
        null
    }
}
