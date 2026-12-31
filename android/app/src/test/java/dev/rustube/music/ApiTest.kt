package dev.rustube.music

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test

class ApiTest {
    @Test
    fun parsesDurations() {
        assertEquals(249, parseDur("4:09"))
        assertEquals(3723, parseDur("1:02:03"))
        assertEquals(30, parseDur(" 0:30 "))
        assertNull(parseDur("2019"))
        assertNull(parseDur("4:xx"))
    }

    @Test
    fun sha1MatchesKnownVector() {
        assertEquals("a9993e364706816aba3e25717850c26c9cd0d89d", sha1Hex("abc"))
    }

    @Test
    fun thumbIsResizedOrFallsBack() {
        val item = JSONObject("""{"thumbnail":{"thumbnails":[{"url":"https://x/a=w60-h60"},{"url":"https://x/a=w544-h544-l90-rj"}]}}""")
        assertEquals("https://x/a=w120-h120-l90-rj", thumbOf(item, "vid"))
        assertEquals("https://i.ytimg.com/vi/vid/mqdefault.jpg", thumbOf(JSONObject(), "vid"))
        assertEquals("https://x/a=w544-h544-l90-rj", bigThumb("https://x/a=w120-h120-l90-rj"))
    }

    @Test
    fun walkFlattensShelves() {
        val page = JSONObject(
            """{"contents":[{"musicShelfRenderer":{"title":{"runs":[{"text":"Songs"}]},"contents":[
            {"musicResponsiveListItemRenderer":{"playlistItemData":{"videoId":"v1"},"menu":{"likeStatus":"LIKE"},"flexColumns":[
              {"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"Song"}]}}},
              {"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"Artist • Album • 4:09"}]}}}]}},
            {"musicResponsiveListItemRenderer":{"navigationEndpoint":{"browseEndpoint":{"browseId":"UCa"}},"flexColumns":[
              {"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"Band"}]}}},
              {"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"1M"}]}}}]}}]}},
            {"musicCarouselShelfRenderer":{"header":{"h":{"title":{"runs":[{"text":"Albums"}]}}},"contents":[
            {"musicTwoRowItemRenderer":{"title":{"runs":[{"text":"Mix"}]},"subtitle":{"runs":[{"text":"Playlist"}]},
              "navigationEndpoint":{"watchPlaylistEndpoint":{"playlistId":"PL1"}}}}]}}]}""",
        )
        val rows = ArrayList<Row>()
        walk(page, rows)
        assertEquals(
            listOf(
                Row.Header("Songs"),
                Row.Song(Track("v1", "Song", "Artist", 249, "https://i.ytimg.com/vi/v1/mqdefault.jpg", true)),
                Row.Link("UCa", "Band", "1M", ""),
                Row.Header("Albums"),
                Row.Link("VLPL1", "Mix", "Playlist", ""),
            ),
            rows,
        )
    }

    @Test
    fun findsContinuation() {
        assertEquals("T1", continuation(JSONObject("""{"a":[{"continuationEndpoint":{"continuationCommand":{"token":"T1"}}}]}""")))
        assertEquals("T2", continuation(JSONObject("""{"c":[{"nextContinuationData":{"continuation":"T2"}}]}""")))
        assertNull(continuation(JSONObject("""{"contents":[]}""")))
    }

    @Test
    fun washAveragesCells() {
        // 4×2: левая половина красная, правая — синяя с одной белой точкой.
        val red = 0xFFFF0000.toInt()
        val blue = 0xFF0000FF.toInt()
        val white = 0xFFFFFFFF.toInt()
        val cells = washColors(intArrayOf(red, red, blue, white, red, red, blue, blue), 4, 2, 2)
        assertEquals(listOf(red, 0xFF7F7FFF.toInt(), red, blue), cells.toList())
        // Картинка меньше сетки: каждая клетка берёт ближайшую точку, ничего не падает.
        assertEquals(List(9) { red }, washColors(intArrayOf(red), 1, 1, 3).toList())
        assertEquals(4, washColors(IntArray(0), 0, 0, 2).size)
        // Сглаживание: ровный цвет остаётся ровным, а резкая граница становится плавным переходом.
        assertTrue(smoothWash(IntArray(4) { red }, 2, 8).all { it == red })
        val row = smoothWash(intArrayOf(red, blue, red, blue), 2, 8).take(8).map { it shr 16 and 0xFF }
        assertEquals(row.sortedDescending(), row)
        assertTrue(row.first() > 200 && row.last() < 55 && row.zipWithNext().all { (a, b) -> a - b < 90 })
    }

    @Test
    fun readsTimedLyrics() {
        val page = JSONObject(
            """{"contents":{"x":{"timedLyricsModel":{"lyricsData":{"timedLyricsData":[
            {"lyricLine":"♪","cueRange":{"startTimeMilliseconds":"0","endTimeMilliseconds":"18870"}},
            {"lyricLine":"We're no strangers to love","cueRange":{"startTimeMilliseconds":"18870"}},
            {"lyricLine":"You know the rules","cueRange":{"startTimeMilliseconds":22850}}]}}}}}""",
        )
        val timed = timedLines(page)!!
        assertTrue(timed.synced)
        assertEquals(LyricLine(18870, "We're no strangers to love"), timed.lines[1])
        assertEquals(22850L, timed.lines[2].at)
        // У клипов те же строки приходят без времени — это обычный текст.
        val untimed = timedLines(JSONObject("""{"timedLyricsData":[{"lyricLine":"One"},{"lyricLine":"Two"}]}"""))!!
        assertTrue(!untimed.synced)
        assertEquals(2, untimed.lines.size)
        assertNull(timedLines(JSONObject("""{"contents":[]}""")))
    }

    @Test
    fun parsesLrc() {
        val lines = parseLrc("[ar:Somebody]\n[00:12.50] First\n[01:05.00][00:30.25]Chorus\n[00:20.00]\nno time here\n")
        assertEquals(listOf(LyricLine(12500, "First"), LyricLine(20000, "♪"), LyricLine(30250, "Chorus"), LyricLine(65000, "Chorus")), lines)
    }

    @Test
    fun cleansTitlesAndPicksByDuration() {
        assertEquals("Song", cleanTitle("Song (Official Video) [Remastered 2011]"))
        assertEquals("Song (feat. Other)", cleanTitle("Song (feat. Other) (Lyric Video)"))
        assertEquals("Half (open", cleanTitle("Half (open"))
        val found = org.json.JSONArray(
            """[{"duration":300.0,"syncedLyrics":"[00:01.00] wrong version"},
            {"duration":214.0,"syncedLyrics":null,"plainLyrics":"plain one\nplain two"},
            {"duration":212.5,"syncedLyrics":"[00:18.87] right"}]""",
        )
        val (synced, plain) = pickLrclib(found, 213)
        assertEquals(LyricLine(18870, "right"), synced!![0])
        assertEquals(2, plain!!.size)
        assertNull(pickLrclib(found, 100).first)
    }

    /** Живая проверка против YouTube: ./gradlew test -Dlive=1 */
    @Test
    fun liveSearchStreamAndDownload() {
        assumeTrue(System.getProperty("live") != null)
        val found = Api.search("daft punk get lucky")
        assertNotNull(found)
        val track = (found!!.first() as Row.Song).track
        println("LIVE track: ${track.title} — ${track.artist} ${track.dur}s ${track.id}")
        val home = Api.browse("FEmusic_home")
        println("LIVE home rows: ${home?.first?.size}")
        assertTrue(home!!.first.isNotEmpty())
        val radio = Api.radio(track.id)
        println("LIVE radio: ${radio?.size}")
        assertTrue(radio!!.size > 5)
        val lyrics = Api.lyrics(track)
        println("LIVE lyrics: ${lyrics?.lines?.size} lines, synced=${lyrics?.synced}, first=${lyrics?.lines?.firstOrNull()}")
        assertNotNull(lyrics)
        for (q in 0..2) {
            val s = Api.stream(track.id, q)
            assertNotNull(s)
            println("LIVE stream q=$q: ${s!!.length} bytes, ${s.seconds}s, webm=${s.webm}")
        }
        val file = java.io.File.createTempFile("rustube", ".m4a")
        val started = System.currentTimeMillis()
        val s = Api.download(track.id, { file })
        println("LIVE download: ${file.length()} bytes in ${System.currentTimeMillis() - started} ms")
        assertNotNull(s)
        assertEquals(s!!.length, file.length())
        file.delete()
    }
}
