package dev.rustube.music

import android.app.Application
import android.content.Context
import android.content.SharedPreferences
import android.os.Handler
import android.os.Looper
import android.util.Log
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import java.util.Locale
import java.util.concurrent.Executors

lateinit var app: Application
    private set

private val mainHandler = Handler(Looper.getMainLooper())
private val pool = Executors.newCachedThreadPool()

/** Работа с сетью и диском — в фоне. */
fun bg(block: () -> Unit) {
    pool.execute {
        try {
            block()
        } catch (e: Throwable) {
            Log.e("RusTube", "background task failed", e)
        }
    }
}

/** Всё состояние экрана и плеер меняются только в главном потоке. */
fun ui(block: () -> Unit) {
    if (Looper.myLooper() == Looper.getMainLooper()) block() else mainHandler.post(block)
}

object Lang {
    var ru by mutableStateOf(false)
}

fun tr(ru: String, en: String) = if (Lang.ru) ru else en

fun fmtTime(seconds: Long): String = "%d:%02d".format(seconds / 60, seconds % 60)

object Prefs {
    private val sp: SharedPreferences by lazy { app.getSharedPreferences("settings", Context.MODE_PRIVATE) }
    fun int(key: String, default: Int) = sp.getInt(key, default)
    fun put(key: String, value: Int) = sp.edit().putInt(key, value).apply()
    fun has(key: String) = sp.contains(key)
}

/**
 * Сессия после входа: куки YouTube. Лежат в личном хранилище приложения, недоступном другим
 * программам, и прикладываются только к запросам на music.youtube.com (см. `Api.innertube`).
 */
object Session {
    private val sp: SharedPreferences by lazy { app.getSharedPreferences("session", Context.MODE_PRIVATE) }

    fun load() {
        val cookie = sp.getString("cookie", null)
        val sapisid = sp.getString("sapisid", null)
        Api.auth = if (cookie != null && sapisid != null) Auth(cookie, sapisid) else null
        S.loggedIn = Api.loggedIn
    }

    fun set(cookie: String, sapisid: String) {
        sp.edit().putString("cookie", cookie).putString("sapisid", sapisid).apply()
        load()
    }

    fun clear() {
        sp.edit().clear().apply()
        load()
    }
}

class Page(val id: Long, val key: String, val collection: Boolean) {
    val rows = mutableStateListOf<Row>()
}

/** Состояние приложения. Читается интерфейсом, меняется из главного потока. */
object S {
    const val HOME = 0
    const val SEARCH = 1
    const val LIBRARY = 2
    const val QUEUE = 3

    var tab by mutableIntStateOf(HOME)
    val stacks = List(3) { mutableStateListOf<Page>() } // история переходов для «Главной», «Поиска», «Медиатеки»
    var status by mutableStateOf("")
    var query by mutableStateOf("")
    var loggedIn by mutableStateOf(false)

    var queue by mutableStateOf<List<Track>>(emptyList())
    var unshuffled: List<Track>? = null // исходный порядок, пока включено перемешивание
    var pos by mutableIntStateOf(0)
    var started by mutableStateOf(false) // queue[pos] выбран для воспроизведения
    var playing by mutableStateOf(false)
    var volume by mutableFloatStateOf(1f) // собственная громкость плеера, отдельно от громкости телефона
    var loading by mutableStateOf(false)
    var shuffle by mutableStateOf(false)
    var repeat by mutableIntStateOf(0) // 0 — нет, 1 — вся очередь, 2 — один трек
    var quality by mutableIntStateOf(Api.QUALITY_NORMAL)
    val heard = ArrayDeque<String>() // недавно игравшее — для перемешивания

    var liked by mutableStateOf<Set<String>>(emptySet())
    var saved by mutableStateOf<Set<String>>(emptySet()) // треки, которые лежат на диске

    var nowPlaying by mutableStateOf(false)
    var lyricsOpen by mutableStateOf(false)
    var lyrics by mutableStateOf<Lyrics?>(null)
    var lyricsNote by mutableStateOf("") // что показать, пока текста нет: «ищу» или «не нашлось»
    var lyricsFor: String? = null
    var eqOpen by mutableStateOf(false)
    var loginOpen by mutableStateOf(false)

    var queuePage: Long? = null // страница, из которой набрана очередь (пока она догружается)
    var radioGen = 0
    var navGen = 0
    var pageSeq = 0L
    var libraryStale = false

    val current: Track? get() = if (started) queue.getOrNull(pos) else null
    val page: Page? get() = stacks.getOrNull(tab)?.lastOrNull()
}

class App : Application() {
    override fun onCreate() {
        super.onCreate()
        app = this
        Lang.ru = if (Prefs.has("ru")) Prefs.int("ru", 0) == 1 else Locale.getDefault().language in setOf("ru", "uk", "be")
        Api.russian = Lang.ru
        S.quality = Prefs.int("quality", Api.QUALITY_NORMAL)
        Api.quality = S.quality
        S.shuffle = Prefs.int("shuffle", 0) == 1
        S.volume = Prefs.int("volume", 100).coerceIn(0, 100) / 100f
        S.repeat = Prefs.int("repeat", 0)
        Eq.load()
        Session.load()
        Offline.refreshSaved()
        bg { Offline.sweep(true) } // убрать недокачанное с прошлого раза
    }
}

// ---------- переходы по страницам ----------

object Nav {
    private fun noteLiked(rows: List<Row>, all: Boolean) {
        val ids = rows.mapNotNull { (it as? Row.Song)?.track?.takeIf { t -> all || t.liked }?.id }
        if (ids.isNotEmpty()) S.liked = S.liked + ids
    }

    private fun libraryRows(): Pair<List<Row>, String?>? {
        // Сохранённое на диск показываем первым: оно доступно и без сети, и без входа.
        val rows = ArrayList<Row>()
        val saved = Offline.links()
        if (saved.isNotEmpty()) {
            rows.add(Row.Header(tr("Офлайн", "Offline")))
            rows.addAll(saved)
        }
        if (!Api.loggedIn) {
            rows.add(Row.Login)
            return rows to null
        }
        val playlists = Api.browse("FEmusic_liked_playlists") ?: return if (rows.isEmpty()) null else rows to null
        rows.add(Row.Header(tr("Медиатека", "Library")))
        rows.add(Row.Link("FEmusic_liked_videos", tr("Треки", "Songs"), "", ""))
        rows.add(Row.Link("FEmusic_liked_albums", tr("Альбомы", "Albums"), "", ""))
        rows.add(Row.Link("FEmusic_library_corpus_track_artists", tr("Исполнители", "Artists"), "", ""))
        rows.add(Row.Header(tr("Плейлисты", "Playlists")))
        rows.addAll(playlists.first.filterIsInstance<Row.Link>())
        return rows to null
    }

    /** Строка-действие «сохранить для офлайна» / «удалить офлайн-копию» для плейлиста. */
    fun offlineAction(playlist: String): Row = if (Offline.isSaved(playlist)) {
        Row.Action("unsave:$playlist", tr("✕  Удалить офлайн-копию", "✕  Remove offline copy"), tr("Файлы будут стёрты с телефона", "The files will be deleted from the phone"))
    } else {
        Row.Action("save:$playlist", tr("↓  Сохранить для офлайна", "↓  Save for offline"), tr("Скачать все треки на этот телефон", "Download every track to this phone"))
    }

    /**
     * Загрузить страницу в фоне. `root` — заменить содержимое вкладки, иначе открыть «вглубь».
     * Первая порция показывается сразу, остальное длинного плейлиста дописывается следом.
     */
    fun open(tab: Int, id: String, title: String, root: Boolean) {
        val generation = ++S.navGen
        S.status = tr("Загрузка…", "Loading…")
        bg {
            val loaded = when {
                id == "@library" -> libraryRows()
                id == "@search" -> Api.search(title)?.let { it to null }
                id.startsWith("@offline:") -> Offline.rows(id.removePrefix("@offline:"))?.let { it to null }
                else -> Api.browse(id)
            }
            ui {
                if (S.navGen != generation) return@ui
                if (loaded == null) {
                    S.status = tr("Нет связи с YouTube Music", "Cannot reach YouTube Music")
                    return@ui
                }
                if (loaded.first.isEmpty()) {
                    S.status = tr("Здесь пусто", "Nothing here")
                    return@ui
                }
                val likedPage = id == "VLLM"
                noteLiked(loaded.first, likedPage)
                val offlinePage = if (id.startsWith("@offline:")) id.removePrefix("@offline:") else null
                val collection = isCollection(id) || offlinePage != null
                val rows = ArrayList(loaded.first)
                if (!root) {
                    rows.add(0, Row.Header(title))
                    // Плейлисты и альбомы можно сохранить на диск (кроме служебного списка «Треки»).
                    if (collection && id != "FEmusic_liked_videos") rows.add(1, offlineAction(offlinePage ?: id))
                }
                val page = Page(++S.pageSeq, id, collection)
                page.rows.addAll(rows)
                if (root) S.stacks[tab].clear()
                S.stacks[tab].add(page)
                S.status = ""
                loaded.second?.let { more(page, it, likedPage) }
            }
        }
    }

    private fun more(page: Page, first: String, likedPage: Boolean) = bg {
        var token = first
        repeat(40) {
            val (rows, next) = Api.browseMore(token) ?: return@bg
            if (rows.isEmpty()) return@bg
            ui {
                noteLiked(rows, likedPage)
                if (S.queuePage == page.id) Playback.append(rows.mapNotNull { (it as? Row.Song)?.track })
                page.rows.addAll(rows)
            }
            token = next ?: return@bg
        }
    }

    fun loadRoot(tab: Int) {
        when (tab) {
            S.HOME -> open(S.HOME, "FEmusic_home", "", true)
            S.LIBRARY -> open(S.LIBRARY, "@library", "", true)
        }
    }

    fun select(tab: Int) {
        S.tab = tab
        if (tab == S.LIBRARY && S.libraryStale) {
            S.libraryStale = false
            S.stacks[S.LIBRARY].clear()
        }
        if (tab != S.QUEUE && tab != S.SEARCH && S.stacks[tab].isEmpty()) loadRoot(tab)
    }

    fun search(query: String) {
        val q = query.trim()
        if (q.isEmpty()) return
        S.tab = S.SEARCH
        open(S.SEARCH, "@search", q, true)
    }

    /** Шаг назад внутри вкладки. false — идти некуда. */
    fun back(): Boolean {
        val stack = S.stacks.getOrNull(S.tab) ?: return false
        if (stack.size <= 1) return false
        S.navGen++ // отменить страницу, которая ещё грузится
        stack.removeAt(stack.lastIndex)
        S.status = ""
        return true
    }

    fun canGoBack() = (S.stacks.getOrNull(S.tab)?.size ?: 0) > 1

    /** Нажатие на строку-действие. */
    fun runAction(action: String, title: String) {
        val kind = action.substringBefore(':')
        val playlist = action.substringAfter(':')
        if (kind == "save") {
            Offline.save(playlist, title)
        } else {
            Offline.remove(playlist)
            S.status = tr("Офлайн-копия удалена", "Offline copy removed")
        }
        S.libraryStale = true
        refreshActions()
    }

    /** Строки-действия на открытых страницах приводятся в соответствие с тем, что сохранено. */
    fun refreshActions() {
        for (stack in S.stacks) for (page in stack) {
            for (i in page.rows.indices) {
                val row = page.rows[i] as? Row.Action ?: continue
                val fresh = offlineAction(row.id.substringAfter(':'))
                if (fresh != row) page.rows[i] = fresh
            }
        }
    }

    /** Нажатие на строку списка. `index` — номер строки на странице или в очереди. */
    fun click(index: Int) {
        if (S.tab == S.QUEUE) {
            Playback.playIndex(index)
            S.nowPlaying = true
            return
        }
        val page = S.page ?: return
        when (val row = page.rows.getOrNull(index)) {
            is Row.Song -> {
                if (page.collection) Playback.playCollection(page, index) else Playback.startRadio(row.track)
                S.nowPlaying = true // включили трек — проваливаемся на его страницу
            }
            is Row.Link -> open(S.tab, row.id, row.title, false)
            is Row.Action -> runAction(row.id, page.rows.firstNotNullOfOrNull { (it as? Row.Header)?.title } ?: "")
            Row.Login -> S.loginOpen = true
            else -> {}
        }
    }

    fun setLanguage(ru: Boolean) {
        Lang.ru = ru
        Api.russian = ru
        Prefs.put("ru", if (ru) 1 else 0)
        // Страницы приходят с сервера уже на нужном языке — перечитываем их.
        S.stacks.forEach { it.clear() }
        select(S.tab)
    }

    fun logout() {
        Session.clear()
        S.liked = emptySet()
        S.stacks[S.LIBRARY].clear()
        S.status = tr("Вы вышли из аккаунта", "Signed out")
        if (S.tab == S.LIBRARY) loadRoot(S.LIBRARY)
    }

    fun loggedIn() {
        S.loginOpen = false
        S.stacks.forEach { it.clear() }
        S.status = tr("Вход выполнен", "Signed in")
        select(S.tab)
    }

    /** Поставить или снять «Нравится» текущему треку. */
    fun toggleLike() {
        val track = S.current ?: return
        if (!Api.loggedIn) {
            S.status = tr("Чтобы ставить «Нравится», войдите в аккаунт", "Sign in to like songs")
            return
        }
        val on = track.id !in S.liked
        S.liked = if (on) S.liked + track.id else S.liked - track.id
        bg {
            if (!Api.like(track.id, on)) ui {
                S.liked = if (on) S.liked - track.id else S.liked + track.id
                S.status = tr("Не удалось изменить отметку", "Could not change the like")
            }
        }
    }

    fun loadLyrics() {
        val track = S.current ?: return
        if (S.lyricsFor == track.id) return
        S.lyricsFor = track.id
        S.lyrics = null
        S.lyricsNote = tr("Ищу текст…", "Looking for lyrics…")
        bg {
            val found = Api.lyrics(track)
            ui {
                if (S.lyricsFor == track.id) {
                    S.lyrics = found
                    S.lyricsNote = if (found == null) tr("Для этого трека текста нет", "No lyrics for this song") else ""
                }
            }
        }
    }
}
