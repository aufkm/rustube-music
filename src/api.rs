//! Неофициальный API YouTube Music (InnerTube) + получение аудиопотока через yt-dlp.
use serde_json::{Value, json};
use crate::objc::http;
use std::io::Write;
use std::process::Command;
use std::sync::RwLock;

#[derive(Clone)]
pub struct Track {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub dur: u32, // секунды, 0 — неизвестно
    pub thumb: String,
    pub liked: bool, // отмечен «Нравится» в аккаунте
}

/// Строка списка на любой странице.
#[derive(Clone)]
pub enum Row {
    Header(String),
    Track(Track),
    /// Ссылка на плейлист, альбом, исполнителя.
    Link { id: String, title: String, sub: String, thumb: String },
    /// Действие по двойному клику: `id` вида `save:<id плейлиста>` / `unsave:<id плейлиста>`.
    Action { id: String, title: String, sub: String },
    Login,
}

const TOOLS_PATH: &str = "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin";
const ORIGIN: &str = "https://music.youtube.com";

// ---------- сессия ----------

struct Auth {
    cookie: String,
    sapisid: String,
}
static AUTH: RwLock<Option<Auth>> = RwLock::new(None);

pub fn support_dir(name: &str) -> std::path::PathBuf {
    let home = std::env::var("HOME").unwrap_or_default();
    std::path::Path::new(&home).join("Library/Application Support").join(name)
}

fn session_file() -> std::path::PathBuf {
    let dir = support_dir("RusTube Music");
    // Сессия от прежнего названия приложения переезжает, а не теряется.
    let old = support_dir("YouTube Music Player");
    if !dir.exists() && old.join("session").exists() && std::fs::rename(&old, &dir).is_err() {
        return old.join("session");
    }
    dir.join("session")
}

pub fn logged_in() -> bool {
    AUTH.read().unwrap().is_some()
}

/// Запомнить сессию после входа. Файл доступен только владельцу (0600).
pub fn set_session(cookie: String, sapisid: String) {
    use std::os::unix::fs::OpenOptionsExt;
    let path = session_file();
    use std::os::unix::fs::PermissionsExt;
    let dir = path.parent().unwrap();
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    let _ = std::fs::remove_file(&path);
    if let Ok(mut f) = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path) {
        let _ = write!(f, "{sapisid}\n{cookie}");
    }
    *AUTH.write().unwrap() = Some(Auth { cookie, sapisid });
}

pub fn load_session() {
    use std::os::unix::fs::PermissionsExt;
    sweep_cookie_files();
    if let Some(dir) = session_file().parent() {
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    if let Ok(text) = std::fs::read_to_string(session_file()) {
        if let Some((sapisid, cookie)) = text.split_once('\n') {
            *AUTH.write().unwrap() = Some(Auth { cookie: cookie.to_string(), sapisid: sapisid.to_string() });
        }
    }
}

pub fn logout() {
    let _ = std::fs::remove_file(session_file());
    *AUTH.write().unwrap() = None;
}

unsafe extern "C" {
    fn CC_SHA1(data: *const u8, len: u32, md: *mut u8) -> *mut u8;
}

pub fn sha1_hex(s: &str) -> String {
    let mut md = [0u8; 20];
    unsafe { CC_SHA1(s.as_ptr(), s.len() as u32, md.as_mut_ptr()) };
    md.iter().map(|b| format!("{b:02x}")).collect()
}

// ---------- запросы ----------

/// Запрос к API YouTube Music. Данные сессии прикладываются только здесь —
/// то есть уходят исключительно на music.youtube.com по HTTPS и никуда больше.
fn innertube(endpoint: &str, mut body: Value) -> Option<Value> {
    body["context"] = json!({"client": {"clientName": "WEB_REMIX", "clientVersion": "1.20251201.01.00",
        "hl": if crate::objc::is_ru() { "ru" } else { "en" }}});
    let mut headers = vec![("Content-Type", "application/json".to_string()), ("Origin", ORIGIN.to_string())];
    if let Some(auth) = AUTH.read().unwrap().as_ref() {
        let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
        let hash = sha1_hex(&format!("{ts} {} {ORIGIN}", auth.sapisid));
        headers.push(("Cookie", auth.cookie.clone()));
        headers.push(("Authorization", format!("SAPISIDHASH {ts}_{hash}")));
        headers.push(("X-Goog-AuthUser", "0".to_string()));
        headers.push(("X-Origin", ORIGIN.to_string()));
    }
    let url = format!("{ORIGIN}/youtubei/v1/{endpoint}?prettyPrint=false");
    serde_json::from_slice(&http(&url, &headers, Some(body.to_string().as_bytes()))?).ok()
}

/// Скачать небольшой файл (обложку). Без данных сессии.
pub fn fetch(url: &str) -> Option<Vec<u8>> {
    http(url, &[], None).filter(|bytes| !bytes.is_empty())
}

const IOS_UA: &str = "com.google.ios.youtube/20.10.4 (iPhone16,2; U; CPU iOS 18_3_2 like Mac OS X;)";

/// Быстрый старт: YouTube без дополнительных проверок отдаёт напрямую только первый мегабайт
/// трека (около минуты звука), зато за доли секунды. Скачиваем его во временный файл и играем
/// локально, пока yt-dlp готовит полный поток. Возвращает путь к файлу.
pub fn quick_stream(id: &str) -> Option<String> {
    let body = json!({
        "context": {"client": {"clientName": "IOS", "clientVersion": "20.10.4", "deviceMake": "Apple",
            "deviceModel": "iPhone16,2", "osName": "iPhone", "osVersion": "18.3.2.22D82", "hl": "en"}},
        "videoId": id, "contentCheckOk": true, "racyCheckOk": true,
    });
    let headers = [("Content-Type", "application/json".to_string()), ("User-Agent", IOS_UA.to_string())];
    let bytes = http("https://www.youtube.com/youtubei/v1/player?prettyPrint=false", &headers, Some(body.to_string().as_bytes()))?;
    let resp: Value = serde_json::from_slice(&bytes).ok()?;
    let formats = resp["streamingData"]["adaptiveFormats"].as_array()?;
    // Тот же формат, что потом скачает yt-dlp: иначе переход на полный файл был бы слышен.
    let itag = if low_quality() { 139 } else { 140 };
    let url = formats.iter().find(|f| f["itag"] == itag)?["url"].as_str()?;
    let head = http(url, &[("User-Agent", IOS_UA.to_string()), ("Range", "bytes=0-1048575".to_string())], None)?;
    if head.len() < 64 * 1024 {
        return None;
    }
    let path = quick_file();
    std::fs::write(&path, head).ok()?;
    Some(path.to_string_lossy().into_owned())
}

/// Папка со скачанными треками — своя у каждого запущенного экземпляра.
pub fn cache_dir() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("rustube-music-{}", std::process::id()))
}

/// При запуске: убрать папки экземпляров, которые уже не работают, и создать свою.
pub fn clear_cache() {
    unsafe extern "C" {
        fn kill(pid: i32, signal: i32) -> i32;
    }
    if let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(pid) = name.strip_prefix("rustube-music-").and_then(|p| p.parse::<i32>().ok()) else { continue };
            // Сигнал 0 ничего не посылает, а только проверяет, жив ли процесс.
            if pid == std::process::id() as i32 || unsafe { kill(pid, 0) } != 0 {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
    let _ = std::fs::create_dir_all(cache_dir());
}

/// Файл для начала трека: каждый новый быстрый старт удаляет предыдущие.
fn quick_file() -> std::path::PathBuf {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = cache_dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for e in entries.flatten() {
            if e.file_name().to_string_lossy().starts_with("start-") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    // Имя меняется, чтобы плеер не принял новый трек за закешированный старый.
    dir.join(format!("start-{}.m4a", SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)))
}

// ---------- разбор ответов ----------

/// Собирает все значения с ключом `key` на любой глубине: так разбор не ломается,
/// когда YouTube перекладывает блоки ответа с места на место.
fn collect<'a>(v: &'a Value, key: &str, out: &mut Vec<&'a Value>) {
    match v {
        Value::Object(map) => {
            for (k, val) in map {
                if k == key { out.push(val) } else { collect(val, key, out) }
            }
        }
        Value::Array(items) => items.iter().for_each(|i| collect(i, key, out)),
        _ => {}
    }
}

fn runs_text(v: &Value) -> String {
    v["runs"].as_array().map(|r| r.iter().filter_map(|x| x["text"].as_str()).collect()).unwrap_or_default()
}

fn parse_dur(s: &str) -> Option<u32> {
    if !s.contains(':') {
        return None;
    }
    s.trim().split(':').try_fold(0u32, |acc, part| Some(acc * 60 + part.parse::<u32>().ok()?))
}

/// Обложка элемента в размере 120 px (хватает и списку, и плееру); запасной вариант — кадр видео.
fn thumb(item: &Value, id: &str) -> String {
    let mut found = Vec::new();
    collect(item, "thumbnails", &mut found);
    match found.first().and_then(|t| t.as_array()?.last()?["url"].as_str()) {
        Some(url) => match url.rfind("=w") {
            Some(i) => format!("{}=w120-h120-l90-rj", &url[..i]),
            None => url.to_string(),
        },
        None if id.is_empty() => String::new(),
        None => format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg"),
    }
}

/// Стоит ли у элемента отметка «Нравится».
fn is_liked(item: &Value) -> bool {
    let mut found = Vec::new();
    collect(item, "likeStatus", &mut found);
    found.iter().any(|s| s.as_str() == Some("LIKE"))
}

/// Качество звука: 0 — обычное (AAC 128 кбит/с), 1 — экономное (HE-AAC 48 кбит/с),
/// 2 — высокое (AAC 256 кбит/с; только с подпиской Premium и после входа).
pub static QUALITY: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
pub const QUALITY_LOW: u8 = 1;
pub const QUALITY_HIGH: u8 = 2;

fn quality() -> u8 {
    QUALITY.load(std::sync::atomic::Ordering::Relaxed)
}

fn low_quality() -> bool {
    quality() == QUALITY_LOW
}

/// Высокое качество YouTube отдаёт только вошедшему подписчику, поэтому для него (и только
/// для него) сессия передаётся в yt-dlp: файлом с правами 0600 в закрытой папке приложения,
/// который удаляется сразу после скачивания. В командную строку попадает лишь путь к файлу.
fn cookie_file() -> Option<std::path::PathBuf> {
    use std::os::unix::fs::OpenOptionsExt;
    static SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let guard = AUTH.read().unwrap();
    let auth = guard.as_ref()?;
    let expires = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() + 365 * 86400;
    let mut text = String::from("# Netscape HTTP Cookie File\n");
    for pair in auth.cookie.split(';') {
        if let Some((name, value)) = pair.trim().split_once('=') {
            text.push_str(&format!(".youtube.com\tTRUE\t/\tTRUE\t{expires}\t{name}\t{value}\n"));
        }
    }
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = support_dir("RusTube Music").join(format!("ytdlp-{}-{n}.txt", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path).ok()?;
    f.write_all(text.as_bytes()).ok()?;
    Some(path)
}

/// Убрать файлы для yt-dlp, оставшиеся от аварийно завершившихся запусков.
fn sweep_cookie_files() {
    unsafe extern "C" {
        fn kill(pid: i32, signal: i32) -> i32;
    }
    let Ok(entries) = std::fs::read_dir(support_dir("RusTube Music")) else { return };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let pid = name.strip_prefix("ytdlp-").and_then(|r| r.split('-').next()).and_then(|p| p.parse::<i32>().ok());
        if let Some(pid) = pid {
            if pid == std::process::id() as i32 || unsafe { kill(pid, 0) } != 0 {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

/// Строка-список: трек либо ссылка (например, исполнитель в медиатеке).
fn list_item(r: &Value) -> Option<Row> {
    let col = |i: usize| runs_text(&r["flexColumns"][i]["musicResponsiveListItemFlexColumnRenderer"]["text"]);
    // Вторая колонка: «Исполнитель • Альбом • 4:09» либо просто исполнитель.
    let info = col(1);
    let Some(id) = r["playlistItemData"]["videoId"].as_str() else {
        let id = r["navigationEndpoint"]["browseEndpoint"]["browseId"].as_str()?.to_string();
        return Some(Row::Link { id, title: col(0), sub: info, thumb: thumb(r, "") });
    };
    let parts: Vec<&str> = info.split(" • ").collect();
    let fixed = runs_text(&r["fixedColumns"][0]["musicResponsiveListItemFixedColumnRenderer"]["text"]);
    let dur = parse_dur(&fixed).or_else(|| parts.iter().rev().find_map(|p| parse_dur(p))).unwrap_or(0);
    Some(Row::Track(Track {
        id: id.to_string(),
        title: col(0),
        artist: parts.first().unwrap_or(&"").to_string(),
        dur,
        thumb: thumb(r, id),
        liked: is_liked(r),
    }))
}

/// Плитка: плейлист, альбом, исполнитель или отдельный трек.
fn tile(r: &Value) -> Option<Row> {
    let (title, sub) = (runs_text(&r["title"]), runs_text(&r["subtitle"]));
    let nav = &r["navigationEndpoint"];
    if let Some(id) = nav["browseEndpoint"]["browseId"].as_str() {
        return Some(Row::Link { id: id.to_string(), title, sub, thumb: thumb(r, "") });
    }
    if let Some(id) = nav["watchEndpoint"]["videoId"].as_str() {
        return Some(Row::Track(Track { id: id.to_string(), title, artist: sub, dur: 0, thumb: thumb(r, id), liked: is_liked(r) }));
    }
    let id = nav["watchPlaylistEndpoint"]["playlistId"].as_str()?;
    Some(Row::Link { id: format!("VL{id}"), title, sub, thumb: thumb(r, "") })
}

/// Обходит ответ в порядке следования блоков и превращает его в плоский список строк.
fn walk(v: &Value, rows: &mut Vec<Row>) {
    match v {
        Value::Object(map) => {
            for (k, val) in map {
                match k.as_str() {
                    "musicCarouselShelfRenderer" | "musicShelfRenderer" => {
                        let mut titles = Vec::new();
                        collect(&val["header"], "title", &mut titles);
                        let title = titles.first().map(|t| runs_text(t)).unwrap_or_else(|| runs_text(&val["title"]));
                        if !title.is_empty() {
                            rows.push(Row::Header(title));
                        }
                        walk(&val["contents"], rows);
                    }
                    "musicResponsiveListItemRenderer" => rows.extend(list_item(val)),
                    "musicTwoRowItemRenderer" => rows.extend(tile(val)),
                    _ => walk(val, rows),
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|i| walk(i, rows)),
        _ => {}
    }
}

fn continuation(v: &Value) -> Option<String> {
    let mut found = Vec::new();
    collect(v, "continuationCommand", &mut found);
    if let Some(token) = found.first().and_then(|c| c["token"].as_str()) {
        return Some(token.to_string());
    }
    collect(v, "nextContinuationData", &mut found);
    found.first().and_then(|c| c["continuation"].as_str()).map(str::to_string)
}

/// Плейлисты, альбомы и «мои треки» — страницы, которые играются целиком и по порядку.
pub fn is_collection(id: &str) -> bool {
    id.starts_with("VL") || id.starts_with("MPREb") || id == "FEmusic_liked_videos"
}

/// Любая страница: главная, медиатека, плейлист, альбом, исполнитель.
/// Возвращает строки и, для длинных плейлистов, метку продолжения.
pub fn browse(id: &str) -> Option<(Vec<Row>, Option<String>)> {
    let resp = innertube("browse", json!({"browseId": id}))?;
    let mut rows = Vec::new();
    walk(&resp, &mut rows);
    let token = if is_collection(id) { continuation(&resp) } else { None };
    Some((rows, token))
}

/// Следующая порция длинного плейлиста.
pub fn browse_more(token: &str) -> Option<(Vec<Row>, Option<String>)> {
    let resp = innertube("browse", json!({"continuation": token}))?;
    let mut rows = Vec::new();
    walk(&resp, &mut rows);
    let token = continuation(&resp);
    Some((rows, token))
}

/// Поиск треков.
pub fn search(query: &str) -> Option<Vec<Row>> {
    // params — фильтр «только композиции».
    let resp = innertube("search", json!({"query": query, "params": "EgWKAQIIAWoMEA4QChADEAQQCRAF"}))?;
    let mut items = Vec::new();
    collect(&resp, "musicResponsiveListItemRenderer", &mut items);
    Some(items.into_iter().filter_map(list_item).filter(|r| matches!(r, Row::Track(_))).collect())
}

/// «Радио» по треку: похожая музыка, как автоочередь в YouTube Music.
pub fn radio(id: &str) -> Option<Vec<Track>> {
    let resp = innertube(
        "next",
        json!({"videoId": id, "playlistId": format!("RDAMVM{id}"), "isAudioOnly": true,
               "enablePersistentPlaylistPanel": true, "tunerSettingValue": "AUTOMIX_SETTING_NORMAL"}),
    )?;
    let mut items = Vec::new();
    collect(&resp, "playlistPanelVideoRenderer", &mut items);
    let tracks = items
        .into_iter()
        .filter_map(|p| {
            let id = p["videoId"].as_str()?;
            Some(Track {
                id: id.to_string(),
                title: runs_text(&p["title"]),
                artist: p["shortBylineText"]["runs"][0]["text"].as_str().unwrap_or("").to_string(),
                dur: parse_dur(&runs_text(&p["lengthText"])).unwrap_or(0),
                thumb: thumb(p, id),
                liked: is_liked(p),
            })
        })
        .collect();
    Some(tracks)
}

/// Строка текста песни: с какой секунды она звучит (у текста без таймингов — 0) и сама строка.
#[derive(Clone, Debug, PartialEq)]
pub struct LyricLine {
    pub at: f64,
    pub text: String,
}

pub struct Lyrics {
    pub lines: Vec<LyricLine>,
    /// У строк есть время: текст подсвечивается и прокручивается вслед за песней.
    pub synced: bool,
}

const MUSIC_APP_UA: &str = "com.google.android.apps.youtube.music/7.21.50 (Linux; U; Android 14) gzip";

/// Текст песни. Построчные тайминги YouTube отдаёт только мобильному приложению и не для всех
/// треков; если их нет, тайминги ищутся в открытой базе LRCLIB (по названию, исполнителю и
/// длительности — туда уходят только они, без данных сессии). Иначе — текст без таймингов.
pub fn lyrics(track: &Track) -> Option<Lyrics> {
    let mut plain = None;
    if let Some(page_id) = lyrics_page(&track.id) {
        match mobile_lyrics(&page_id).as_ref().and_then(timed_lines) {
            Some((lines, true)) => return Some(Lyrics { lines, synced: true }),
            Some((lines, false)) => plain = Some(lines),
            None => plain = web_lyrics(&page_id),
        }
    }
    let (synced, other) = lrclib(&track.title, &track.artist, track.dur);
    if let Some(lines) = synced {
        return Some(Lyrics { lines, synced: true });
    }
    plain.or(other).map(|lines| Lyrics { lines, synced: false })
}

/// Адрес страницы с текстом (`MPLY…`) для трека.
fn lyrics_page(id: &str) -> Option<String> {
    let resp = innertube("next", json!({"videoId": id}))?;
    let mut ids = Vec::new();
    collect(&resp, "browseId", &mut ids);
    ids.iter().filter_map(|v| v.as_str()).find(|s| s.starts_with("MPLY")).map(str::to_string)
}

/// Страница текста глазами мобильного приложения: в ней есть время каждой строки. Без данных сессии.
fn mobile_lyrics(page_id: &str) -> Option<Value> {
    let body = json!({
        "context": {"client": {"clientName": "ANDROID_MUSIC", "clientVersion": "7.21.50", "hl": "en"}},
        "browseId": page_id,
    });
    let headers = [("Content-Type", "application/json".to_string()), ("User-Agent", MUSIC_APP_UA.to_string())];
    let url = format!("{ORIGIN}/youtubei/v1/browse?prettyPrint=false");
    serde_json::from_slice(&http(&url, &headers, Some(body.to_string().as_bytes()))?).ok()
}

/// Текст без таймингов — как его показывает сайт.
fn web_lyrics(page_id: &str) -> Option<Vec<LyricLine>> {
    let page = innertube("browse", json!({"browseId": page_id}))?;
    let mut shelves = Vec::new();
    collect(&page, "musicDescriptionShelfRenderer", &mut shelves);
    let lines = plain_lines(&runs_text(&shelves.first()?["description"]));
    (!lines.is_empty()).then_some(lines)
}

fn plain_lines(text: &str) -> Vec<LyricLine> {
    let text = text.trim();
    if text.is_empty() {
        return Vec::new();
    }
    text.lines().map(|l| LyricLine { at: 0.0, text: l.trim().to_string() }).collect()
}

/// Строки из ответа мобильного клиента и признак, что у каждой есть время начала.
fn timed_lines(page: &Value) -> Option<(Vec<LyricLine>, bool)> {
    let mut found = Vec::new();
    collect(page, "timedLyricsData", &mut found);
    let mut synced = true;
    let lines: Vec<LyricLine> = found
        .first()?
        .as_array()?
        .iter()
        .filter_map(|line| {
            let text = line["lyricLine"].as_str()?.trim().to_string();
            let start = &line["cueRange"]["startTimeMilliseconds"];
            let ms = start.as_str().and_then(|s| s.parse::<f64>().ok()).or(start.as_f64());
            synced &= ms.is_some();
            Some(LyricLine { at: ms.unwrap_or(0.0) / 1000.0, text })
        })
        .collect();
    (!lines.is_empty()).then_some((lines, synced))
}

/// Текст в формате LRC: `[01:02.50] строка`. Пустая строка — проигрыш.
fn parse_lrc(text: &str) -> Vec<LyricLine> {
    let mut lines = Vec::new();
    for raw in text.lines() {
        let mut rest = raw.trim();
        let mut times = Vec::new();
        while let Some((tag, tail)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            // Служебные метки вроде [ar:Исполнитель] — не время.
            let Some(at) = lrc_time(tag) else { break };
            times.push(at);
            rest = tail.trim_start();
        }
        let text = if rest.is_empty() { "♪" } else { rest };
        lines.extend(times.into_iter().map(|at| LyricLine { at, text: text.to_string() }));
    }
    lines.sort_by(|a, b| a.at.total_cmp(&b.at));
    lines
}

fn lrc_time(tag: &str) -> Option<f64> {
    let (minutes, seconds) = tag.split_once(':')?;
    let seconds = seconds.trim().parse::<f64>().ok().filter(|s| (0.0..60.0).contains(s))?;
    Some(minutes.trim().parse::<u32>().ok()? as f64 * 60.0 + seconds)
}

/// Название без пометок вроде «(Official Video)» — в базах текстов их нет.
fn clean_title(title: &str) -> String {
    const NOISE: [&str; 9] = ["official", "video", "audio", "lyric", "visualizer", "remaster", "клип", "видео", "текст"];
    let mut out = String::new();
    let mut rest = title;
    while let Some(open) = rest.find(['(', '[']) {
        let close = if rest[open..].starts_with('(') { ')' } else { ']' };
        let Some(len) = rest[open..].find(close) else { break };
        let inside = rest[open + 1..open + len].to_lowercase();
        out.push_str(&rest[..open]);
        if !NOISE.iter().any(|word| inside.contains(word)) {
            out.push_str(&rest[open..=open + len]);
        }
        rest = &rest[open + len + 1..];
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn percent_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Из найденных в LRCLIB записей — текст той, что совпадает с треком по длительности:
/// с таймингами (первое значение) либо, если таких нет, обычный (второе).
fn pick_lrclib(found: &Value, dur: u32) -> (Option<Vec<LyricLine>>, Option<Vec<LyricLine>>) {
    let fits: Vec<&Value> = found
        .as_array()
        .map(|records| records.iter().filter(|r| (r["duration"].as_f64().unwrap_or(0.0) - dur as f64).abs() <= 2.0).collect())
        .unwrap_or_default();
    let text = |key: &str, parse: fn(&str) -> Vec<LyricLine>| {
        fits.iter().filter_map(|r| r[key].as_str()).map(parse).find(|lines| !lines.is_empty())
    };
    (text("syncedLyrics", parse_lrc), text("plainLyrics", plain_lines))
}

/// Текст из открытой базы LRCLIB. Без длительности не ищем: по ней отличается нужная запись
/// (у клипа и у альбомной версии время строк разное).
fn lrclib(title: &str, artist: &str, dur: u32) -> (Option<Vec<LyricLine>>, Option<Vec<LyricLine>>) {
    let title = clean_title(title);
    if dur == 0 || title.is_empty() {
        return (None, None);
    }
    // Сначала исполнитель как есть, затем только первый из перечисленных.
    let first = artist.split([',', '&']).next().unwrap_or("").trim();
    let mut plain = None;
    for name in [artist.trim(), first] {
        let url = format!("https://lrclib.net/api/search?track_name={}&artist_name={}", percent_encode(&title), percent_encode(name));
        let agent = [("User-Agent", format!("RusTube Music {}", env!("CARGO_PKG_VERSION")))];
        if let Some(found) = http(&url, &agent, None).and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok()) {
            let (synced, other) = pick_lrclib(&found, dur);
            if synced.is_some() {
                return (synced, None);
            }
            plain = plain.or(other);
        }
        if first == artist.trim() {
            break;
        }
    }
    (None, plain)
}

/// Поставить или снять «Нравится».
pub fn like(id: &str, on: bool) -> bool {
    let endpoint = if on { "like/like" } else { "like/removelike" };
    innertube(endpoint, json!({"target": {"videoId": id}})).is_some_and(|r| r.get("error").is_none())
}

const KEEP_TRACKS: usize = 10;

/// Скачать трек целиком (AAC/m4a) в указанный файл. Возвращает точную длительность в секундах
/// (0 — неизвестна): плеер для этого формата сообщает длину вдвое больше настоящей.
pub fn download_to(id: &str, dest: &std::path::Path) -> Result<u32, String> {
    let ytdlp = ["/opt/homebrew/bin/yt-dlp", "/usr/local/bin/yt-dlp"]
        .into_iter()
        .find(|p| std::path::Path::new(p).exists())
        .ok_or(crate::objc::tr("Не найден yt-dlp: brew install yt-dlp", "yt-dlp not found: brew install yt-dlp"))?;
    let partial = dest.with_extension("download");
    let run = |format: &str, cookies: Option<&std::path::Path>| {
        let mut cmd = Command::new(ytdlp);
        cmd.env("PATH", TOOLS_PATH)
            .args(["-f", format, "--fixup", "never", "--no-part", "--no-playlist"])
            .args(["--no-warnings", "-q", "--no-progress", "--no-simulate"])
            .args(["--print", "%(duration)s %(format_id)s", "-o"])
            .arg(&partial);
        if let Some(cookies) = cookies {
            cmd.arg("--cookies").arg(cookies);
        }
        cmd.arg(format!("https://music.youtube.com/watch?v={id}")).output()
    };
    let cookies = if quality() == QUALITY_HIGH { cookie_file() } else { None };
    let mut out = match &cookies {
        Some(file) => {
            let out = run("141/140/bestaudio[ext=m4a]/18", Some(file));
            let _ = std::fs::remove_file(file);
            out
        }
        None if low_quality() => run("139/140/bestaudio[ext=m4a]/18", None),
        None => run("140/bestaudio[ext=m4a]/18", None),
    }
    .map_err(|e| e.to_string())?;
    if cookies.is_some() && !out.status.success() {
        // С сессией не вышло — берём обычное качество без неё.
        let _ = std::fs::remove_file(&partial);
        out = run("140/bestaudio[ext=m4a]/18", None).map_err(|e| e.to_string())?;
    }
    if out.status.success() && std::fs::rename(&partial, dest).is_ok() {
        let printed = String::from_utf8_lossy(&out.stdout);
        let mut fields = printed.lines().next().unwrap_or("").split_whitespace();
        let duration = fields.next().and_then(|d| d.parse::<f64>().ok());
        if std::env::var_os("YTM_DEBUG").is_some() {
            eprintln!("downloaded {id}: format {}", fields.next().unwrap_or("?"));
        }
        return Ok(duration.map_or(0, |d| d.round() as u32));
    }
    let _ = std::fs::remove_file(&partial);
    let err = String::from_utf8_lossy(&out.stderr);
    Err(format!("{}: {}", crate::objc::tr("Не удалось получить трек", "Could not get the track"), err.lines().last().unwrap_or("?")))
}

/// Файл трека для воспроизведения: офлайн-копия, если она есть, иначе временный файл
/// (скачивается при необходимости). Локальный файл нужен, чтобы звук можно было обрабатывать
/// эквалайзером и мгновенно перематывать.
pub fn download(id: &str) -> Result<(String, u32), String> {
    let saved = crate::offline::path(id);
    if saved.exists() {
        return Ok((saved.to_string_lossy().into_owned(), crate::offline::duration(id)));
    }
    let dir = cache_dir();
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(format!("{id}.m4a"));
    if path.exists() {
        return Ok((path.to_string_lossy().into_owned(), 0));
    }
    // Держим во временной папке только несколько последних треков.
    let mut tracks: Vec<_> = std::fs::read_dir(&dir)
        .map_err(|e| e.to_string())?
        .flatten()
        .filter(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.ends_with(".m4a") && !name.starts_with("start-")
        })
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    tracks.sort();
    while tracks.len() >= KEEP_TRACKS {
        let _ = std::fs::remove_file(tracks.remove(0).1);
    }
    let duration = download_to(id, &path)?;
    Ok((path.to_string_lossy().into_owned(), duration))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_timed_lyrics() {
        let page = json!({"contents": {"x": {"timedLyricsModel": {"lyricsData": {"timedLyricsData": [
            {"lyricLine": "♪", "cueRange": {"startTimeMilliseconds": "0", "endTimeMilliseconds": "18870"}},
            {"lyricLine": "We're no strangers to love", "cueRange": {"startTimeMilliseconds": "18870"}},
            {"lyricLine": "You know the rules", "cueRange": {"startTimeMilliseconds": 22850}}]}}}}});
        let (lines, synced) = timed_lines(&page).unwrap();
        assert!(synced);
        assert_eq!(lines[1], LyricLine { at: 18.87, text: "We're no strangers to love".into() });
        assert_eq!(lines[2].at, 22.85);
        // У клипов те же строки приходят без времени — это обычный текст.
        let untimed = json!({"timedLyricsData": [{"lyricLine": "One"}, {"lyricLine": "Two"}]});
        let (lines, synced) = timed_lines(&untimed).unwrap();
        assert!(!synced);
        assert_eq!(lines.len(), 2);
        assert!(timed_lines(&json!({"contents": []})).is_none());
    }

    #[test]
    fn parses_lrc() {
        let lines = parse_lrc("[ar:Somebody]\n[00:12.50] First\n[01:05.00][00:30.25]Chorus\n[00:20.00]\nno time here\n");
        let got: Vec<(f64, &str)> = lines.iter().map(|l| (l.at, l.text.as_str())).collect();
        assert_eq!(got, [(12.5, "First"), (20.0, "♪"), (30.25, "Chorus"), (65.0, "Chorus")]);
    }

    #[test]
    fn cleans_titles_and_picks_by_duration() {
        assert_eq!(clean_title("Song (Official Video) [Remastered 2011]"), "Song");
        assert_eq!(clean_title("Song (feat. Other) (Lyric Video)"), "Song (feat. Other)");
        assert_eq!(clean_title("Half (open"), "Half (open");
        assert_eq!(percent_encode("AC/DC & Ко"), "AC%2FDC%20%26%20%D0%9A%D0%BE");
        let found = json!([
            {"duration": 300.0, "syncedLyrics": "[00:01.00] wrong version"},
            {"duration": 214.0, "syncedLyrics": null, "plainLyrics": "plain one\nplain two"},
            {"duration": 212.5, "syncedLyrics": "[00:18.87] right"}]);
        let (synced, plain) = pick_lrclib(&found, 213);
        assert_eq!(synced.unwrap()[0], LyricLine { at: 18.87, text: "right".into() });
        assert_eq!(plain.unwrap().len(), 2);
        assert!(pick_lrclib(&found, 100).0.is_none());
    }

    #[test]
    fn parses_durations() {
        assert_eq!(parse_dur("4:09"), Some(249));
        assert_eq!(parse_dur("1:02:03"), Some(3723));
        assert_eq!(parse_dur(" 0:30 "), Some(30));
        // Без двоеточия это не длительность, а, например, год альбома.
        assert_eq!(parse_dur("2019"), None);
        assert_eq!(parse_dur("Album"), None);
        assert_eq!(parse_dur("4:xx"), None);
    }

    #[test]
    fn sha1_matches_known_vectors() {
        assert_eq!(sha1_hex("abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(sha1_hex(""), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
    }

    #[test]
    fn thumb_is_resized_or_falls_back_to_video_frame() {
        let item = json!({ "thumbnail": { "thumbnails": [
            { "url": "https://lh3.example/a=w60-h60" },
            { "url": "https://lh3.example/a=w544-h544-l90-rj" },
        ] } });
        assert_eq!(thumb(&item, "vid"), "https://lh3.example/a=w120-h120-l90-rj");
        assert_eq!(thumb(&json!({}), "vid"), "https://i.ytimg.com/vi/vid/mqdefault.jpg");
        assert_eq!(thumb(&json!({}), ""), "");
    }

    fn text(s: &str) -> Value {
        json!({ "runs": [{ "text": s }] })
    }

    fn list_row(video: Option<&str>, title: &str, info: &str, fixed: Option<&str>) -> Value {
        let mut r = json!({
            "flexColumns": [
                { "musicResponsiveListItemFlexColumnRenderer": { "text": text(title) } },
                { "musicResponsiveListItemFlexColumnRenderer": { "text": text(info) } },
            ],
        });
        match video {
            Some(id) => r["playlistItemData"] = json!({ "videoId": id }),
            None => r["navigationEndpoint"] = json!({ "browseEndpoint": { "browseId": "UCartist" } }),
        }
        if let Some(f) = fixed {
            r["fixedColumns"] = json!([{ "musicResponsiveListItemFixedColumnRenderer": { "text": text(f) } }]);
        }
        json!({ "musicResponsiveListItemRenderer": r })
    }

    #[test]
    fn walk_flattens_shelves_into_rows() {
        let mut liked = list_row(Some("v1"), "Song", "Artist • Album • 4:09", None);
        liked["musicResponsiveListItemRenderer"]["menu"] = json!({ "likeStatus": "LIKE" });
        let page = json!({ "contents": [
            { "musicShelfRenderer": {
                "title": text("Songs"),
                "contents": [
                    liked,
                    list_row(Some("v2"), "Other", "Band", Some("1:02:03")),
                    list_row(None, "Artist", "1M subscribers", None),
                ],
            } },
            { "musicCarouselShelfRenderer": {
                "header": { "musicCarouselShelfBasicHeaderRenderer": { "title": text("Albums") } },
                "contents": [
                    { "musicTwoRowItemRenderer": {
                        "title": text("LP"), "subtitle": text("2019"),
                        "navigationEndpoint": { "browseEndpoint": { "browseId": "MPREb_1" } },
                    } },
                    { "musicTwoRowItemRenderer": {
                        "title": text("Mix"), "subtitle": text("Playlist"),
                        "navigationEndpoint": { "watchPlaylistEndpoint": { "playlistId": "PL1" } },
                    } },
                    { "musicTwoRowItemRenderer": {
                        "title": text("Single"), "subtitle": text("Someone"),
                        "navigationEndpoint": { "watchEndpoint": { "videoId": "v3" } },
                    } },
                ],
            } },
        ] });
        let mut rows = Vec::new();
        walk(&page, &mut rows);
        let seen: Vec<String> = rows
            .iter()
            .map(|r| match r {
                Row::Header(t) => format!("H:{t}"),
                Row::Track(t) => format!("T:{}:{}:{}:{}:{}", t.id, t.title, t.artist, t.dur, t.liked),
                Row::Link { id, title, sub, .. } => format!("L:{id}:{title}:{sub}"),
                _ => "?".into(),
            })
            .collect();
        assert_eq!(seen, [
            "H:Songs",
            "T:v1:Song:Artist:249:true",
            "T:v2:Other:Band:3723:false",
            "L:UCartist:Artist:1M subscribers",
            "H:Albums",
            "L:MPREb_1:LP:2019",
            "L:VLPL1:Mix:Playlist",
            "T:v3:Single:Someone:0:false",
        ]);
    }

    #[test]
    fn finds_continuation_in_both_layouts() {
        let new = json!({ "a": [{ "continuationEndpoint": { "continuationCommand": { "token": "T1" } } }] });
        assert_eq!(continuation(&new).as_deref(), Some("T1"));
        let old = json!({ "continuations": [{ "nextContinuationData": { "continuation": "T2" } }] });
        assert_eq!(continuation(&old).as_deref(), Some("T2"));
        assert_eq!(continuation(&json!({ "contents": [] })), None);
    }

    #[test]
    fn collections_are_playlists_albums_and_liked() {
        assert!(is_collection("VLPL123"));
        assert!(is_collection("MPREb_abc"));
        assert!(is_collection("FEmusic_liked_videos"));
        assert!(!is_collection("UCartist"));
        assert!(!is_collection("FEmusic_home"));
    }
}
