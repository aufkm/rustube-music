@file:OptIn(ExperimentalFoundationApi::class, ExperimentalMaterial3Api::class)

package dev.rustube.music

import android.annotation.SuppressLint
import android.graphics.Bitmap
import android.content.Intent
import android.net.Uri
import android.provider.Settings
import android.webkit.CookieManager
import android.webkit.WebStorage
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.Crossfade
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.drag
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsDraggedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.automirrored.rounded.QueueMusic
import androidx.compose.material.icons.automirrored.rounded.VolumeDown
import androidx.compose.material.icons.automirrored.rounded.VolumeUp
import androidx.compose.material.icons.rounded.ChevronRight
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.DownloadDone
import androidx.compose.material.icons.rounded.Favorite
import androidx.compose.material.icons.rounded.FavoriteBorder
import androidx.compose.material.icons.rounded.Home
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material.icons.rounded.LibraryMusic
import androidx.compose.material.icons.rounded.Lyrics
import androidx.compose.material.icons.rounded.MoreVert
import androidx.compose.material.icons.rounded.MusicNote
import androidx.compose.material.icons.rounded.Pause
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.Repeat
import androidx.compose.material.icons.rounded.RepeatOne
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.Shuffle
import androidx.compose.material.icons.rounded.SkipNext
import androidx.compose.material.icons.rounded.SkipPrevious
import androidx.compose.material.icons.rounded.Tune
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ColorFilter
import androidx.compose.ui.graphics.ColorMatrix
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import coil3.compose.AsyncImage
import coil3.SingletonImageLoader
import coil3.request.ImageRequest
import coil3.request.allowHardware
import coil3.toBitmap
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

private val Accent = Color(0xFFFF4B4B)
private val Background = Color(0xFF0E0E10)
private val Panel = Color(0xFF1B1B1F)
private val PanelHigh = Color(0xFF2A2A30)
private val Dim = Color(0xFFB4B4BE)

// Плавающие панели и поля внутри них: полупрозрачные, сквозь них виден фон в цветах обложки.
private val Glass = Color(0x3D000000)
private val GlassField = Color(0x38000000)
private val GlassHigh = Color(0x2EFFFFFF)

/**
 * Фон в цветах обложки: от неё остаётся несколько усреднённых цветовых пятен (см. `washColors`),
 * которые растягиваются на весь экран плавным переливом. Сверху — затемнение, чтобы читался текст.
 */
/** Цветовые пятна обложки трека; null, пока обложки нет или она не загрузилась. */
@Composable
private fun rememberWash(thumb: String): ImageBitmap? {
    val context = LocalContext.current
    var wash by remember { mutableStateOf<ImageBitmap?>(null) }
    LaunchedEffect(thumb) {
        if (thumb.isEmpty()) {
            wash = null
            return@LaunchedEffect
        }
        // Пиксели читаются напрямую, поэтому картинка нужна в обычной памяти, а не в памяти видеочипа.
        val request = ImageRequest.Builder(context).data(Offline.cover(thumb)).size(96).allowHardware(false).build()
        val image = SingletonImageLoader.get(context).execute(request).image ?: return@LaunchedEffect
        wash = withContext(Dispatchers.Default) {
            val source = image.toBitmap().let { if (it.config == Bitmap.Config.ARGB_8888) it else it.copy(Bitmap.Config.ARGB_8888, false) }
            val pixels = IntArray(source.width * source.height)
            source.getPixels(pixels, 0, source.width, 0, 0, source.width, source.height)
            val cells = washColors(pixels, source.width, source.height, WASH_SIDE)
            Bitmap.createBitmap(smoothWash(cells, WASH_SIDE, WASH_SMOOTH), WASH_SMOOTH, WASH_SMOOTH, Bitmap.Config.ARGB_8888).asImageBitmap()
        }
    }
    return wash
}

@Composable
private fun Backdrop(shade: Float) {
    Box(Modifier.fillMaxSize().background(Background)) {
        val saturated = remember { ColorFilter.colorMatrix(ColorMatrix().apply { setToSaturation(1.35f) }) }
        Crossfade(rememberWash(S.current?.thumb.orEmpty()), animationSpec = tween(700), label = "backdrop") { wash ->
            if (wash != null) {
                Image(
                    bitmap = wash, contentDescription = null, contentScale = ContentScale.FillBounds,
                    colorFilter = saturated, modifier = Modifier.fillMaxSize(),
                )
            }
        }
        Box(Modifier.fillMaxSize().background(Brush.verticalGradient(listOf(Color.Black.copy(alpha = shade), Color.Black.copy(alpha = shade + 0.22f)))))
    }
}

/** Подпись автора. RusTube — от Rust, а не от «рус»: автор из Украины. */
private const val SIGNATURE = "aufkm — are you fucking kidding me?\n" +
    "RusTube = Rust + Tube. \"Rus\" is for Rust, not for Russia. Made in Ukraine. Слава Україні! 🇺🇦"

@Composable
fun AppTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = darkColorScheme(
            primary = Accent, onPrimary = Color.White, background = Background, surface = Panel,
            surfaceContainer = Panel, surfaceContainerHigh = PanelHigh, surfaceContainerLow = Panel,
            onBackground = Color.White, onSurface = Color.White, onSurfaceVariant = Dim,
        ),
        content = content,
    )
}

@Composable
fun AppScreen() {
    LaunchedEffect(Unit) { if (S.stacks[S.HOME].isEmpty()) Nav.select(S.tab) }
    BackHandler(enabled = S.nowPlaying || Nav.canGoBack() || S.tab != S.HOME) {
        when {
            S.nowPlaying -> S.nowPlaying = false
            Nav.canGoBack() -> Nav.back()
            else -> Nav.select(S.HOME)
        }
    }
    Box(Modifier.fillMaxSize()) {
        Backdrop(shade = 0.42f)
        Column(Modifier.fillMaxSize().statusBarsPadding().navigationBarsPadding()) {
            TopPanel()
            Box(Modifier.weight(1f)) { RowList() }
            if (S.status.isNotEmpty()) {
                Text(
                    S.status, color = Dim, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp),
                )
            }
            MiniPlayer()
        }
        AnimatedVisibility(S.nowPlaying, enter = slideInVertically { it }, exit = slideOutVertically { it }) {
            Box(Modifier.fillMaxSize()) { NowPlaying() }
        }
    }
    if (S.eqOpen) EqSheet()
    if (S.loginOpen) LoginDialog()
}

// ---------- верхняя панель ----------

@Composable
private fun TopPanel() {
    Column(
        Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 6.dp).clip(RoundedCornerShape(18.dp)).background(Glass).padding(8.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            // Вкладки — значками, как в версии для Mac.
            Row(Modifier.weight(1f).clip(RoundedCornerShape(10.dp)).background(GlassField)) {
                val tabs = listOf(
                    Triple(Icons.Rounded.Home, tr("Главная", "Home"), S.HOME),
                    Triple(Icons.Rounded.Search, tr("Поиск", "Search"), S.SEARCH),
                    Triple(Icons.Rounded.LibraryMusic, tr("Медиатека", "Library"), S.LIBRARY),
                    Triple(Icons.AutoMirrored.Rounded.QueueMusic, tr("Очередь", "Queue"), S.QUEUE),
                )
                for ((icon, name, tab) in tabs) {
                    val on = S.tab == tab
                    Box(
                        Modifier.weight(1f).padding(2.dp).clip(RoundedCornerShape(8.dp))
                            .background(if (on) GlassHigh else Color.Transparent)
                            .clickable { Nav.select(tab) }.padding(vertical = 7.dp),
                        contentAlignment = Alignment.Center,
                    ) { Icon(icon, name, tint = if (on) Color.White else Dim, modifier = Modifier.size(22.dp)) }
                }
            }
            AppMenu()
        }
        Spacer(Modifier.height(8.dp))
        Row(verticalAlignment = Alignment.CenterVertically) {
            IconButton(onClick = { Nav.back() }, enabled = Nav.canGoBack(), modifier = Modifier.size(36.dp)) {
                Icon(Icons.AutoMirrored.Rounded.ArrowBack, tr("Назад", "Back"), tint = if (Nav.canGoBack()) Color.White else Color(0xFF55555C))
            }
            SearchField(Modifier.weight(1f))
        }
    }
}

@Composable
private fun SearchField(modifier: Modifier) {
    val focus = LocalFocusManager.current
    Row(
        modifier.clip(RoundedCornerShape(10.dp)).background(GlassField).padding(horizontal = 10.dp, vertical = 9.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(Icons.Rounded.Search, null, tint = Dim, modifier = Modifier.size(18.dp))
        Spacer(Modifier.width(8.dp))
        Box(Modifier.weight(1f)) {
            if (S.query.isEmpty()) Text(tr("Трек, исполнитель, альбом…", "Song, artist, album…"), color = Dim, fontSize = 15.sp, maxLines = 1)
            BasicTextField(
                value = S.query, onValueChange = { S.query = it }, singleLine = true,
                textStyle = TextStyle(color = Color.White, fontSize = 15.sp), cursorBrush = SolidColor(Accent),
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                keyboardActions = KeyboardActions(onSearch = {
                    focus.clearFocus()
                    Nav.search(S.query)
                }),
                modifier = Modifier.fillMaxWidth(),
            )
        }
        if (S.query.isNotEmpty()) {
            Icon(Icons.Rounded.Close, tr("Очистить", "Clear"), tint = Dim, modifier = Modifier.size(18.dp).clickable { S.query = "" })
        }
    }
}

@Composable
private fun AppMenu() {
    var open by remember { mutableStateOf(false) }
    var about by remember { mutableStateOf(false) }
    val context = LocalContext.current
    Box {
        IconButton(onClick = { open = true }, modifier = Modifier.size(40.dp)) { Icon(Icons.Rounded.MoreVert, tr("Меню", "Menu"), tint = Color.White) }
        DropdownMenu(open, onDismissRequest = { open = false }) {
            fun item(text: String, action: () -> Unit) = Pair(text, action)
            val quality = when (S.quality) {
                Api.QUALITY_LOW -> tr("48 кбит/с (экономно)", "48 kbps (data saver)")
                Api.QUALITY_HIGH -> tr("Opus 160 кбит/с (высокое)", "Opus 160 kbps (high)")
                else -> tr("AAC 128 кбит/с", "AAC 128 kbps")
            }
            val items = listOf(
                if (S.loggedIn) item(tr("Выйти из аккаунта", "Sign out")) { Nav.logout() } else item(tr("Войти в аккаунт…", "Sign in…")) { S.loginOpen = true },
                item(tr("Качество звука: $quality", "Audio quality: $quality")) {
                    S.quality = when (S.quality) {
                        Api.QUALITY_NORMAL -> Api.QUALITY_HIGH
                        Api.QUALITY_HIGH -> Api.QUALITY_LOW
                        else -> Api.QUALITY_NORMAL
                    }
                    Api.quality = S.quality
                    Prefs.put("quality", S.quality)
                },
                item(tr("Эквалайзер", "Equalizer")) { S.eqOpen = true },
                item(tr("Не ограничивать в фоне…", "Don’t restrict in background…")) {
                    // Системный экран: разрешить приложению работать без ограничений батареи.
                    try {
                        context.startActivity(Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, Uri.parse("package:${context.packageName}")))
                    } catch (_: Exception) {
                        try {
                            context.startActivity(Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS))
                        } catch (_: Exception) {
                        }
                    }
                },
                item(tr("Switch to English", "Переключить на русский")) { Nav.setLanguage(!Lang.ru) },
                item(tr("О приложении", "About")) { about = true },
            )
            for ((text, action) in items) {
                DropdownMenuItem(text = { Text(text) }, onClick = {
                    open = false
                    action()
                })
            }
        }
    }
    if (about) {
        Dialog(onDismissRequest = { about = false }) {
            Column(Modifier.clip(RoundedCornerShape(18.dp)).background(Panel).padding(20.dp)) {
                Text("RusTube Music ${BuildInfo.VERSION}", color = Color.White, fontWeight = FontWeight.Bold, fontSize = 18.sp)
                Spacer(Modifier.height(10.dp))
                Text(SIGNATURE, color = Dim, fontSize = 13.sp)
            }
        }
    }
}

// ---------- списки ----------

@Composable
private fun RowList() {
    if (S.tab == S.QUEUE) {
        if (S.queue.isEmpty()) {
            Hint(tr("Очередь пуста", "The queue is empty"))
        } else {
            val state = rememberLazyListState()
            LaunchedEffect(Unit) { state.scrollToItem((S.pos - 2).coerceAtLeast(0)) }
            LazyColumn(Modifier.fillMaxSize(), state = state) {
                itemsIndexed(S.queue) { i, t -> SongRow(t, i, current = S.started && i == S.pos) }
            }
        }
        return
    }
    val page = S.page
    if (page == null) {
        Hint(if (S.tab == S.SEARCH) tr("Введите запрос в строке поиска", "Type a query in the search field") else "")
        return
    }
    key(page.id) {
        LazyColumn(Modifier.fillMaxSize(), state = rememberLazyListState()) {
            itemsIndexed(page.rows) { i, row ->
                when (row) {
                    is Row.Header -> Text(
                        row.title, color = Color.White, fontSize = 19.sp, fontWeight = FontWeight.Bold,
                        modifier = Modifier.padding(start = 16.dp, end = 16.dp, top = 18.dp, bottom = 6.dp),
                    )
                    is Row.Song -> SongRow(row.track, i, current = S.current?.id == row.track.id)
                    is Row.Link -> ItemRow(row.thumb, row.title, row.sub, onClick = { Nav.click(i) }) {
                        Icon(Icons.Rounded.ChevronRight, null, tint = Dim)
                    }
                    is Row.Action -> Column(Modifier.fillMaxWidth().clickable { Nav.click(i) }.padding(horizontal = 16.dp, vertical = 10.dp)) {
                        Text(row.title, color = Accent, fontSize = 15.sp, fontWeight = FontWeight.Medium)
                        Text(row.sub, color = Dim, fontSize = 13.sp)
                    }
                    Row.Login -> Column(Modifier.fillMaxWidth().padding(16.dp)) {
                        Text(tr("Войдите, чтобы увидеть свои плейлисты и отметки «Нравится»", "Sign in to see your playlists and likes"), color = Dim, fontSize = 14.sp)
                        TextButton(onClick = { Nav.click(i) }) { Text(tr("Войти в аккаунт Google", "Sign in with Google"), color = Accent) }
                    }
                }
            }
        }
    }
}

@Composable
private fun Hint(text: String) {
    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) { Text(text, color = Dim, fontSize = 14.sp) }
}

@Composable
private fun Cover(url: String, size: Int) {
    val shape = RoundedCornerShape(6.dp)
    if (url.isEmpty()) {
        Box(Modifier.size(size.dp).clip(shape).background(PanelHigh), contentAlignment = Alignment.Center) {
            Icon(Icons.Rounded.MusicNote, null, tint = Dim, modifier = Modifier.size((size / 2).dp))
        }
    } else {
        AsyncImage(
            model = Offline.cover(url), contentDescription = null, contentScale = ContentScale.Crop,
            modifier = Modifier.size(size.dp).clip(shape).background(PanelHigh),
        )
    }
}

@Composable
private fun ItemRow(
    thumb: String, title: String, sub: String, onClick: () -> Unit, onLongClick: (() -> Unit)? = null,
    titleColor: Color = Color.White, trailing: @Composable () -> Unit,
) {
    Row(
        Modifier.fillMaxWidth().combinedClickable(onClick = onClick, onLongClick = onLongClick).padding(horizontal = 16.dp, vertical = 7.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Cover(thumb, 46)
        Spacer(Modifier.width(12.dp))
        Column(Modifier.weight(1f)) {
            Text(title, color = titleColor, fontSize = 15.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (sub.isNotEmpty()) Text(sub, color = Dim, fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        trailing()
    }
}

@Composable
private fun SongRow(track: Track, index: Int, current: Boolean) {
    var menu by remember { mutableStateOf(false) }
    val sub = if (track.dur > 0) "${track.artist} • ${fmtTime(track.dur.toLong())}" else track.artist
    Box {
        ItemRow(
            track.thumb, track.title, sub, onClick = { Nav.click(index) }, onLongClick = { menu = true },
            titleColor = if (current) Accent else Color.White,
        ) {
            if (track.id in S.saved) Icon(Icons.Rounded.DownloadDone, tr("Сохранён", "Saved"), tint = Dim, modifier = Modifier.size(18.dp))
            if (track.id in S.liked) {
                Spacer(Modifier.width(6.dp))
                Icon(Icons.Rounded.Favorite, tr("Нравится", "Liked"), tint = Accent, modifier = Modifier.size(18.dp))
            }
        }
        DropdownMenu(menu, onDismissRequest = { menu = false }) {
            DropdownMenuItem(text = { Text(tr("Играть", "Play")) }, onClick = {
                menu = false
                Nav.click(index)
            })
            DropdownMenuItem(text = { Text(tr("Играть следующим", "Play next")) }, onClick = {
                menu = false
                Playback.playNext(track)
            })
            DropdownMenuItem(text = { Text(tr("Скачать для офлайна", "Download for offline")) }, onClick = {
                menu = false
                Offline.saveTrack(track)
            })
        }
    }
}

// ---------- плеер ----------

/** Положение в треке: опрашивается дважды в секунду, пока экран виден. */
@Composable
private fun rememberProgress(): Pair<Long, Long> {
    var position by remember { mutableLongStateOf(0L) }
    var duration by remember { mutableLongStateOf(0L) }
    LaunchedEffect(Unit) {
        while (true) {
            val (p, d) = Playback.progress()
            position = p
            duration = d
            delay(400)
        }
    }
    return position to duration
}

/** Тонкий ползунок с круглой ручкой — для перемотки и громкости. Нажатие в любом месте ставит ручку туда. */
@Composable
private fun ThinSlider(
    value: Float, onValueChange: (Float) -> Unit, onValueChangeFinished: () -> Unit, active: Color, modifier: Modifier, enabled: Boolean = true,
) {
    val change by rememberUpdatedState(onValueChange)
    val finish by rememberUpdatedState(onValueChangeFinished)
    Box(
        modifier.pointerInput(enabled) {
            if (!enabled) return@pointerInput
            val edge = 7.dp.toPx() // ручка не выезжает за края
            fun at(x: Float) = change(((x - edge) / (size.width - 2 * edge).coerceAtLeast(1f)).coerceIn(0f, 1f))
            awaitEachGesture {
                val down = awaitFirstDown()
                down.consume()
                at(down.position.x)
                drag(down.id) {
                    it.consume()
                    at(it.position.x)
                }
                finish()
            }
        },
    ) {
        androidx.compose.foundation.Canvas(Modifier.fillMaxSize()) {
            val edge = 7.dp.toPx()
            val track = 4.dp.toPx()
            val y = size.height / 2
            val x = edge + value.coerceIn(0f, 1f) * (size.width - 2 * edge)
            drawRoundRect(GlassHigh, Offset(edge, y - track / 2), Size(size.width - 2 * edge, track), CornerRadius(track / 2))
            if (enabled) {
                drawRoundRect(active, Offset(edge, y - track / 2), Size(x - edge, track), CornerRadius(track / 2))
                drawCircle(Color.White, edge, Offset(x, y))
            }
        }
    }
}

@Composable
private fun SeekBar() {
    val (position, duration) = rememberProgress()
    var dragging by remember { mutableStateOf(false) }
    var dragValue by remember { mutableFloatStateOf(0f) }
    val shown = if (dragging) (dragValue * duration).toLong() else position.coerceAtMost(if (duration > 0) duration else Long.MAX_VALUE)
    Row(verticalAlignment = Alignment.CenterVertically) {
        Text(fmtTime(shown / 1000), color = Dim, fontSize = 11.sp, modifier = Modifier.width(38.dp))
        ThinSlider(
            value = if (dragging) dragValue else if (duration > 0) (position.toFloat() / duration).coerceIn(0f, 1f) else 0f,
            onValueChange = {
                dragging = true
                dragValue = it
            },
            onValueChangeFinished = {
                if (duration > 0) Playback.seekTo((dragValue * duration).toLong())
                dragging = false
            },
            enabled = S.started, active = Accent,
            modifier = Modifier.weight(1f).height(28.dp),
        )
        Text(if (duration > 0) fmtTime(duration / 1000) else "0:00", color = Dim, fontSize = 11.sp, textAlign = TextAlign.End, modifier = Modifier.width(38.dp))
    }
}

@Composable
private fun Control(icon: ImageVector, name: String, tint: Color = Color.White, size: Int = 26, onClick: () -> Unit) {
    IconButton(onClick = onClick) { Icon(icon, name, tint = tint, modifier = Modifier.size(size.dp)) }
}

@Composable
private fun Controls(big: Boolean) {
    // Пять кнопок: «играть» ровно посередине, остальные симметрично по сторонам.
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceEvenly, verticalAlignment = Alignment.CenterVertically) {
        Control(Icons.Rounded.Shuffle, tr("Перемешать", "Shuffle"), tint = if (S.shuffle) Accent else Dim, size = 22) { Playback.toggleShuffle() }
        Control(Icons.Rounded.SkipPrevious, tr("Предыдущий", "Previous"), size = if (big) 36 else 30) { Playback.previous() }
        Box(Modifier.size(if (big) 64.dp else 48.dp), contentAlignment = Alignment.Center) {
            if (S.loading && S.playing) {
                CircularProgressIndicator(color = Accent, strokeWidth = 3.dp, modifier = Modifier.size(if (big) 40.dp else 30.dp))
            } else {
                Control(
                    if (S.playing) Icons.Rounded.Pause else Icons.Rounded.PlayArrow, tr("Пауза / Играть", "Play / Pause"),
                    size = if (big) 48 else 36,
                ) { Playback.toggle() }
            }
        }
        Control(Icons.Rounded.SkipNext, tr("Следующий", "Next"), size = if (big) 36 else 30) { Playback.next() }
        Control(
            if (S.repeat == 2) Icons.Rounded.RepeatOne else Icons.Rounded.Repeat, tr("Повтор", "Repeat"),
            tint = if (S.repeat == 0) Dim else Accent, size = 22,
        ) { Playback.cycleRepeat() }
    }
}

@Composable
private fun EqButton(idle: Color) {
    Control(Icons.Rounded.Tune, tr("Эквалайзер", "Equalizer"), tint = if (Eq.isFlat() && !S.eqOpen) idle else Accent, size = 22) { S.eqOpen = true }
}

@Composable
private fun LikeButton() {
    val liked = S.current?.id in S.liked
    Control(if (liked) Icons.Rounded.Favorite else Icons.Rounded.FavoriteBorder, tr("Нравится", "Like"), tint = if (liked) Accent else Dim, size = 22) {
        Nav.toggleLike()
    }
}

@Composable
private fun MiniPlayer() {
    val track = S.current
    Column(
        Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 6.dp).clip(RoundedCornerShape(18.dp)).background(Glass)
            .padding(horizontal = 10.dp, vertical = 8.dp),
    ) {
        Row(
            Modifier.fillMaxWidth().trackSwipe().clickable(enabled = track != null) { S.nowPlaying = true },
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Cover(track?.thumb ?: "", 44)
            Spacer(Modifier.width(10.dp))
            Column(Modifier.weight(1f)) {
                Text(
                    track?.title ?: tr("Ничего не играет", "Nothing is playing"), color = Color.White, fontSize = 15.sp,
                    fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis,
                )
                Text(
                    track?.artist ?: tr("Нажмите на трек — включить", "Tap a song to play"), color = Dim, fontSize = 13.sp,
                    maxLines = 1, overflow = TextOverflow.Ellipsis,
                )
            }
            EqButton(idle = Dim)
            if (track != null) LikeButton()
        }
        SeekBar()
        Controls(big = false)
    }
}

/**
 * Свайп по обложке или названию листает треки: влево — следующий, вправо — предыдущий.
 * Содержимое едет за пальцем, а новый трек въезжает с противоположной стороны.
 */
@Composable
private fun Modifier.trackSwipe(): Modifier {
    val offset = remember { Animatable(0f) }
    val scope = rememberCoroutineScope()
    return pointerInput(Unit) {
        val threshold = 64.dp.toPx()
        detectHorizontalDragGestures(
            onDragEnd = {
                val x = offset.value
                scope.launch {
                    if (S.started && kotlin.math.abs(x) > threshold) {
                        val side = if (x < 0) -1f else 1f
                        offset.animateTo(side * size.width, tween(110))
                        if (x < 0) Playback.next() else Playback.stepBack()
                        offset.snapTo(-side * size.width * 0.6f)
                    }
                    offset.animateTo(0f, tween(180))
                }
            },
            onDragCancel = { scope.launch { offset.animateTo(0f, tween(180)) } },
        ) { change, dx ->
            change.consume()
            scope.launch { offset.snapTo(offset.value + dx) }
        }
    }.graphicsLayer {
        translationX = offset.value
        alpha = 1f - (kotlin.math.abs(offset.value) / size.width.coerceAtLeast(1f)).coerceIn(0f, 1f) * 0.8f
    }
}

/**
 * Текст песни. Если у строк есть время, звучащая строка подсвечена и держится посередине,
 * а нажатие на любую строку перематывает на неё. Пока текст листают руками, он не убегает.
 */
@Composable
private fun LyricsView() {
    val lyrics = S.lyrics
    if (lyrics == null) {
        Text(S.lyricsNote, color = Dim, fontSize = 16.sp, textAlign = TextAlign.Center)
        return
    }
    if (!lyrics.synced) {
        Text(
            lyrics.lines.joinToString("\n") { it.text }, color = Color.White, fontSize = 17.sp, lineHeight = 26.sp, textAlign = TextAlign.Center,
            modifier = Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(vertical = 12.dp),
        )
        return
    }
    val state = remember(lyrics) { LazyListState() }
    var current by remember(lyrics) { mutableIntStateOf(-1) }
    val dragged by state.interactionSource.collectIsDraggedAsState()
    var touched by remember(lyrics) { mutableLongStateOf(0L) }
    LaunchedEffect(dragged) { if (!dragged && touched != 0L || dragged) touched = android.os.SystemClock.uptimeMillis() }
    LaunchedEffect(lyrics) {
        while (true) {
            // Чуть раньше времени: глаз успевает перейти на строку к её началу.
            val at = Playback.progress().first + 200
            current = lyrics.lines.indexOfLast { it.at <= at }
            delay(100)
        }
    }
    LaunchedEffect(current) {
        if (!dragged && android.os.SystemClock.uptimeMillis() - touched > 3000) state.animateScrollToItem(current.coerceAtLeast(0))
    }
    BoxWithConstraints(Modifier.fillMaxSize()) {
        // Поля в полэкрана: и первая, и последняя строка могут встать посередине.
        LazyColumn(Modifier.fillMaxSize(), state = state, contentPadding = PaddingValues(vertical = (maxHeight / 2 - 24.dp).coerceAtLeast(0.dp))) {
            itemsIndexed(lyrics.lines) { i, line ->
                val color by animateColorAsState(if (i == current) Color.White else Color(0x66FFFFFF), tween(250), label = "lyric")
                Text(
                    line.text.ifEmpty { "♪" }, color = color, fontSize = 22.sp, lineHeight = 29.sp, fontWeight = FontWeight.Bold, textAlign = TextAlign.Center,
                    modifier = Modifier.fillMaxWidth()
                        .clickable(interactionSource = remember { MutableInteractionSource() }, indication = null) {
                            touched = 0L
                            Playback.seekTo(line.at)
                        }
                        .padding(vertical = 9.dp),
                )
            }
        }
    }
}

/** Громкость самого плеера: музыку можно сделать тише, не трогая громкость телефона. */
@Composable
private fun VolumeBar() {
    Row(Modifier.fillMaxWidth().padding(horizontal = 6.dp), verticalAlignment = Alignment.CenterVertically) {
        Icon(Icons.AutoMirrored.Rounded.VolumeDown, tr("Тише", "Quieter"), tint = Dim, modifier = Modifier.size(20.dp).clickable { Playback.setVolume(S.volume - 0.1f, save = true) })
        ThinSlider(
            value = S.volume,
            onValueChange = { Playback.setVolume(it, save = false) },
            onValueChangeFinished = { Playback.setVolume(S.volume, save = true) },
            active = Color.White,
            modifier = Modifier.weight(1f).height(28.dp).padding(horizontal = 8.dp),
        )
        Icon(Icons.AutoMirrored.Rounded.VolumeUp, tr("Громче", "Louder"), tint = Dim, modifier = Modifier.size(20.dp).clickable { Playback.setVolume(S.volume + 0.1f, save = true) })
    }
}

@Composable
private fun NowPlaying() {
    val track = S.current
    LaunchedEffect(track?.id, S.lyricsOpen) { if (S.lyricsOpen) Nav.loadLyrics() }
    Backdrop(shade = 0.3f)
    Column(
        Modifier.fillMaxSize().clickable(enabled = false) {}.statusBarsPadding().navigationBarsPadding().padding(horizontal = 20.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Row(Modifier.fillMaxWidth().padding(top = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            Control(Icons.Rounded.KeyboardArrowDown, tr("Свернуть", "Close"), size = 30) { S.nowPlaying = false }
            Spacer(Modifier.weight(1f))
            EqButton(idle = Color.White)
            Control(Icons.Rounded.Lyrics, tr("Текст песни", "Lyrics"), tint = if (S.lyricsOpen) Accent else Color.White, size = 24) { S.lyricsOpen = !S.lyricsOpen }
            val saved = track?.id in S.saved
            Control(
                if (saved) Icons.Rounded.DownloadDone else Icons.Rounded.Download, tr("Скачать трек для офлайна", "Download track for offline"),
                tint = if (saved) Accent else Color.White, size = 24,
            ) { if (track != null && !saved) Offline.saveTrack(track) }
        }
        Box(Modifier.weight(1f).fillMaxWidth().trackSwipe(), contentAlignment = Alignment.Center) {
            if (S.lyricsOpen) {
                LyricsView()
            } else if (track != null && track.thumb.isNotEmpty()) {
                val cover = Offline.cover(track.thumb)
                AsyncImage(
                    model = if (cover.startsWith("/")) cover else bigThumb(cover), contentDescription = null, contentScale = ContentScale.Crop,
                    modifier = Modifier.fillMaxWidth().aspectRatio(1f).clip(RoundedCornerShape(16.dp)).background(Panel),
                )
            } else {
                Box(Modifier.fillMaxWidth().aspectRatio(1f).clip(RoundedCornerShape(16.dp)).background(Panel), contentAlignment = Alignment.Center) {
                    Icon(Icons.Rounded.MusicNote, null, tint = Dim, modifier = Modifier.size(96.dp))
                }
            }
        }
        Row(Modifier.fillMaxWidth().padding(top = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(track?.title ?: "", color = Color.White, fontSize = 20.sp, fontWeight = FontWeight.Bold, maxLines = 2, overflow = TextOverflow.Ellipsis)
                Text(track?.artist ?: "", color = Dim, fontSize = 15.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            LikeButton()
        }
        if (S.status.isNotEmpty()) Text(S.status, color = Dim, fontSize = 12.sp, maxLines = 1, modifier = Modifier.fillMaxWidth().padding(top = 4.dp))
        Spacer(Modifier.height(8.dp))
        SeekBar()
        Controls(big = true)
        VolumeBar()
        Spacer(Modifier.height(12.dp))
    }
}

// ---------- эквалайзер ----------

@Composable
private fun EqSheet() {
    var version by remember { mutableIntStateOf(0) } // перерисовать после изменения усилений
    var presets by remember { mutableStateOf(false) }
    ModalBottomSheet(onDismissRequest = { S.eqOpen = false }, containerColor = Panel) {
        Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp).padding(bottom = 24.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(tr("Эквалайзер", "Equalizer"), color = Color.White, fontSize = 18.sp, fontWeight = FontWeight.Bold, modifier = Modifier.weight(1f))
                Box {
                    val current = key(version) { Eq.PRESETS.firstOrNull { p -> (0 until 10).all { Eq.gain(it) == p.third[it] } } }
                    TextButton(onClick = { presets = true }) {
                        Text(current?.let { tr(it.first, it.second) } ?: tr("Своя настройка", "Custom"), color = Accent)
                    }
                    DropdownMenu(presets, onDismissRequest = { presets = false }) {
                        for (p in Eq.PRESETS) {
                            DropdownMenuItem(text = { Text(tr(p.first, p.second)) }, onClick = {
                                presets = false
                                for (band in 0 until 10) Eq.setGain(band, p.third[band])
                                version++
                            })
                        }
                    }
                }
                Control(Icons.Rounded.Close, tr("Закрыть", "Close"), tint = Dim, size = 22) { S.eqOpen = false }
            }
            Spacer(Modifier.height(8.dp))
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                for (band in 0 until 10) {
                    Column(horizontalAlignment = Alignment.CenterHorizontally) {
                        val db = key(version) { Eq.gain(band) }
                        Text((if (db > 0) "+" else "") + db.toInt(), color = Dim, fontSize = 10.sp)
                        VerticalSlider(db.toFloat(), -Eq.MAX_DB.toFloat(), Eq.MAX_DB.toFloat()) {
                            Eq.setGain(band, Math.round(it).toDouble())
                            version++
                        }
                        Text(Eq.LABELS[band], color = Dim, fontSize = 10.sp)
                    }
                }
            }
        }
    }
}

@Composable
private fun VerticalSlider(value: Float, min: Float, max: Float, onChange: (Float) -> Unit) {
    Box(
        Modifier.width(30.dp).height(170.dp).pointerInput(Unit) {
            fun at(y: Float) = onChange((max - (y / size.height).coerceIn(0f, 1f) * (max - min)))
            awaitEachGesture {
                val down = awaitFirstDown()
                down.consume()
                at(down.position.y)
                drag(down.id) {
                    it.consume()
                    at(it.position.y)
                }
            }
        },
    ) {
        androidx.compose.foundation.Canvas(Modifier.fillMaxSize()) {
            val x = size.width / 2
            val track = 4.dp.toPx()
            val y = (max - value) / (max - min) * size.height
            val zero = max / (max - min) * size.height
            drawRoundRect(PanelHigh, Offset(x - track / 2, 0f), Size(track, size.height), CornerRadius(track / 2))
            drawRect(Accent, Offset(x - track / 2, minOf(y, zero)), Size(track, kotlin.math.abs(y - zero)))
            drawCircle(Color.White, 8.dp.toPx(), Offset(x, y.coerceIn(8.dp.toPx(), size.height - 8.dp.toPx())))
        }
    }
}

// ---------- вход в аккаунт ----------

private const val LOGIN_URL = "https://accounts.google.com/ServiceLogin?service=youtube&continue=https%3A%2F%2Fmusic.youtube.com%2F"

/**
 * Обычная страница входа Google во встроенном браузере. Пароль в приложение не попадает:
 * когда страница приходит на music.youtube.com, читаются только куки youtube.com,
 * после чего данные браузера стираются.
 */
@SuppressLint("SetJavaScriptEnabled")
@Composable
private fun LoginDialog() {
    Dialog(onDismissRequest = { S.loginOpen = false }, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        Column(Modifier.fillMaxSize().background(Background).statusBarsPadding().navigationBarsPadding()) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Control(Icons.Rounded.Close, tr("Закрыть", "Close")) { S.loginOpen = false }
                Text(tr("Вход в аккаунт Google", "Sign in with Google"), color = Color.White, fontSize = 16.sp)
            }
            AndroidView(
                modifier = Modifier.fillMaxSize(),
                factory = { context ->
                    val cookies = CookieManager.getInstance()
                    cookies.removeAllCookies(null)
                    WebView(context).apply {
                        settings.javaScriptEnabled = true
                        settings.domStorageEnabled = true
                        // Google не пускает встроенные браузеры, поэтому представляемся обычным Chrome.
                        settings.userAgentString = settings.userAgentString.replace("; wv", "").replace(Regex("Version/\\S+ "), "")
                        cookies.setAcceptThirdPartyCookies(this, true)
                        webViewClient = object : WebViewClient() {
                            override fun onPageFinished(view: WebView, url: String) {
                                if (!url.startsWith("https://music.youtube.com")) return
                                val raw = cookies.getCookie("https://music.youtube.com") ?: return
                                val pairs = raw.split(';').map { it.trim() }.filter { it.contains('=') }
                                fun value(name: String) = pairs.firstOrNull { it.startsWith("$name=") }?.substringAfter('=')
                                val sapisid = value("SAPISID") ?: value("__Secure-3PAPISID") ?: return // ещё не вошли
                                Session.set(pairs.joinToString("; "), sapisid)
                                cookies.removeAllCookies(null)
                                WebStorage.getInstance().deleteAllData()
                                Nav.loggedIn()
                            }
                        }
                        loadUrl(LOGIN_URL)
                    }
                },
                onRelease = { it.destroy() },
            )
        }
    }
}

object BuildInfo {
    const val VERSION = "0.5.1"
}
