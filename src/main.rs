//! RusTube Music — нативный плеер YouTube Music: AppKit-окно, системный AVPlayer,
//! никакого браузерного движка.
mod api;
mod eq;
mod login;
mod objc;
mod offline;

use api::{Row, Track};
use objc::*;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::{CStr, c_void};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Condvar, LazyLock, Mutex, MutexGuard, OnceLock};

const APP: &str = "RusTube Music";
const HOME: usize = 0;
const SEARCH: usize = 1;
const LIBRARY: usize = 2;
const QUEUE: usize = 3;
const IMAGE_CACHE_LIMIT: usize = 500;

/// Указатели на элементы интерфейса. Трогаем только из главного потока.
struct Ui {
    window: Id,
    search: Id,
    back: Id,
    tabs: Id,
    table: Id,
    art_column: Id,
    title: Id,
    artist: Id,
    status: Id,
    t_cur: Id,
    t_dur: Id,
    seek: Id,
    play_btn: Id,
    like_btn: Id,
    shuffle_btn: Id,
    repeat_btn: Id,
    eq_btn: Id,
    eq_panel: Id,
    eq_sliders: [Id; 10],
    cover: Id,
    scroll: Id,
    /// Фон окна в цветах обложки.
    tint: Id,
    /// Большая страница играющего трека (показывается вместо списка).
    np: Id,
    np_cover: Id,
    np_title: Id,
    np_artist: Id,
    np_next: Id,
    np_save: Id,
    np_like: Id,
    np_lyrics: Id,
    np_text: Id,
    np_lyrics_btn: Id,
    /// Два плеера: активный играет, запасной готовит полный поток для бесшовной подмены.
    players: [Id; 2],
    delegate: Id,
    para: Id,
}
unsafe impl Send for Ui {}
unsafe impl Sync for Ui {}
static UI: OnceLock<Ui> = OnceLock::new();
static ACTIVE: AtomicUsize = AtomicUsize::new(0);
static HANDOVER_TIMER: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static SHOWN_ROWS: AtomicU64 = AtomicU64::new(u64::MAX);
static SHOWN_COVER: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static REDRAW_PENDING: AtomicBool = AtomicBool::new(false);
static NP_OPEN: AtomicBool = AtomicBool::new(false);
static LYRICS_OPEN: AtomicBool = AtomicBool::new(false);
static SHOWN_LYRICS: AtomicU64 = AtomicU64::new(u64::MAX);
/// Строки показанного текста с таймингами: секунда начала и место строки в тексте (в единицах UTF-16).
static LYRIC_MARKS: Mutex<Vec<(f64, usize, usize)>> = Mutex::new(Vec::new());
/// Какая строка сейчас подсвечена (`usize::MAX` — никакая).
static LYRIC_CUR: AtomicUsize = AtomicUsize::new(usize::MAX);
/// Когда текст последний раз прокручивали руками: пока его читают, он не убегает за песней.
static LYRIC_TOUCHED: Mutex<Option<std::time::Instant>> = Mutex::new(None);

unsafe extern "C" {
    fn arc4random() -> u32;
    fn arc4random_uniform(bound: u32) -> u32;
}

/// Случайное число от 0 до n-1 из системного генератора.
fn rnd(n: usize) -> usize {
    if n < 2 { 0 } else { unsafe { arc4random_uniform(n as u32) as usize } }
}

/// Случайное число от 0 до 1.
fn rnd_unit() -> f64 {
    unsafe { arc4random() as f64 / 4_294_967_296.0 }
}
static SHOWN_BIG_COVER: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static SHOWN_TINT: AtomicPtr<c_void> = AtomicPtr::new(null_mut());

fn ui() -> &'static Ui {
    UI.get().expect("UI not ready")
}
fn player() -> Id {
    ui().players[ACTIVE.load(Relaxed)]
}
fn standby() -> Id {
    ui().players[1 - ACTIVE.load(Relaxed)]
}

struct Page {
    id: u64,
    rows: Vec<Row>,
    collection: bool, // плейлист/альбом: играем целиком, а не «радио»
}

#[derive(Default)]
struct State {
    tab: usize,
    stacks: [Vec<Page>; 3], // история переходов для вкладок «Главная», «Поиск», «Медиатека»
    page_seq: u64,
    rows_ver: u64, // растёт при любом изменении видимого списка
    scroll_top: bool,
    queue: Vec<Track>,
    unshuffled: Option<Vec<Track>>, // исходный порядок, пока включено перемешивание
    pos: usize,
    started: bool, // queue[pos] выбран для воспроизведения
    playing: bool,
    shuffle: bool,
    repeat: u8, // 0 — нет, 1 — вся очередь, 2 — один трек
    volume: f64,
    want: Option<String>,    // id трека, который ждёт скачивания
    interim: Option<String>, // id трека, который пока играет со своего начала (быстрый старт)
    handover: Option<f64>,   // идёт подмена активного плеера запасным
    switch_at: Option<std::time::Instant>, // момент, когда запасной плеер заиграет в такт активному
    queue_page: Option<u64>, // страница-плейлист, из которой набрана очередь (пока она догружается)
    heard: VecDeque<String>, // что играло недавно: при перемешивании такие треки уходят в конец
    lyrics_id: String,       // для какого трека загружен текст
    lyrics: Vec<api::LyricLine>,
    lyrics_synced: bool,
    lyrics_ver: u64,
    start_at: Option<f64>,   // с какой секунды начать, когда поток будет готов
    files: HashMap<String, String>, // id -> скачанный файл трека
    durations: HashMap<String, u32>, // id -> точная длительность скачанного трека
    quick: HashMap<String, String>, // id -> файл с началом трека
    resolving: HashSet<String>,
    failed: HashSet<String>,
    liked: HashSet<String>,
    images: HashMap<String, usize>, // url -> NSImage (0 — не удалось загрузить)
    images_pending: HashSet<String>,
    status: String,
    nav_gen: u64,
    radio_gen: u64,
    autoplay: bool,
    library_stale: bool, // офлайн-раздел изменился: перечитать медиатеку при следующем открытии
}
static STATE: LazyLock<Mutex<State>> = LazyLock::new(Default::default);
/// Блокировку держим коротко и никогда — во время вызовов AppKit (они могут вернуться в наши колбэки).
fn st() -> MutexGuard<'static, State> {
    STATE.lock().unwrap()
}

impl State {
    fn rows(&self) -> &[Row] {
        self.stacks.get(self.tab).and_then(|s| s.last()).map_or(&[], |p| &p.rows)
    }
    fn row_count(&self) -> usize {
        if self.tab == QUEUE { self.queue.len() } else { self.rows().len() }
    }
    fn row(&self, i: usize) -> Option<Row> {
        if self.tab == QUEUE { self.queue.get(i).cloned().map(Row::Track) } else { self.rows().get(i).cloned() }
    }
    fn is_header(&self, i: usize) -> bool {
        self.tab != QUEUE && matches!(self.rows().get(i), Some(Row::Header(_)))
    }
    /// Путь к скачанному треку, если файл ещё на месте.
    fn file(&self, id: &str) -> Option<String> {
        self.files.get(id).filter(|path| std::path::Path::new(path).exists()).cloned()
    }
    fn current(&self) -> Option<&Track> {
        if self.started { self.queue.get(self.pos) } else { None }
    }
    /// Список изменился: перечитать таблицу (и, если это новая страница, прокрутить в начало).
    fn touch(&mut self, scroll_top: bool) {
        self.rows_ver += 1;
        self.scroll_top |= scroll_top;
    }
}

fn debug() -> bool {
    static D: OnceLock<bool> = OnceLock::new();
    *D.get_or_init(|| std::env::var_os("YTM_DEBUG").is_some())
}

fn fmt_time(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

fn set_text(view: Id, s: &str) {
    msg![(); view, c"setStringValue:", ns(s) => Id];
}

fn symbol(name: &str) -> Id {
    msg![Id; cls(c"NSImage"), c"imageWithSystemSymbolName:accessibilityDescription:", ns(name) => Id, null_mut() => Id]
}

fn on_main(selector: &CStr) {
    unsafe {
        let pool = objc_autoreleasePoolPush();
        msg![(); ui().delegate, c"performSelectorOnMainThread:withObject:waitUntilDone:",
            sel(selector) => Sel, null_mut() => Id, false => bool];
        objc_autoreleasePoolPop(pool);
    }
}

/// Из фонового потока: попросить главный поток обновить интерфейс.
fn poke() {
    on_main(c"refresh:");
}

fn save_pref(key: &str, value: f64) {
    let defaults = msg![Id; cls(c"NSUserDefaults"), c"standardUserDefaults"];
    msg![(); defaults, c"setDouble:forKey:", value => f64, ns(key) => Id];
}

fn load_pref(key: &str, default: f64) -> f64 {
    let defaults = msg![Id; cls(c"NSUserDefaults"), c"standardUserDefaults"];
    if msg![Id; defaults, c"objectForKey:", ns(key) => Id].is_null() {
        default
    } else {
        msg![f64; defaults, c"doubleForKey:", ns(key) => Id]
    }
}

// ---------- обложки ----------

static IMAGE_JOBS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static IMAGE_SIGNAL: Condvar = Condvar::new();

/// Картинка из кеша либо null — тогда она ставится в очередь загрузки, а список перерисуется позже.
fn image_for(url: &str) -> Id {
    if url.is_empty() {
        return null_mut();
    }
    {
        let mut s = st();
        if let Some(ptr) = s.images.get(url) {
            return *ptr as Id;
        }
        if !s.images_pending.insert(url.to_string()) {
            return null_mut();
        }
    }
    IMAGE_JOBS.lock().unwrap().push(url.to_string());
    IMAGE_SIGNAL.notify_one();
    null_mut()
}

fn image_worker() {
    loop {
        let url = {
            let mut jobs = IMAGE_JOBS.lock().unwrap();
            loop {
                // Берём последнюю заявку: она от строк, которые видны прямо сейчас.
                match jobs.pop() {
                    Some(url) => break url,
                    None => jobs = IMAGE_SIGNAL.wait(jobs).unwrap(),
                }
            }
        };
        let bytes = std::fs::read(offline::cover_path(&url)).ok().or_else(|| api::fetch(&url));
        let image = bytes.map_or(null_mut(), |bytes| unsafe {
            let pool = objc_autoreleasePoolPush();
            let data = msg![Id; cls(c"NSData"), c"dataWithBytes:length:", bytes.as_ptr() => *const u8, bytes.len() => usize];
            let image = msg![Id; msg![Id; cls(c"NSImage"), c"alloc"], c"initWithData:", data => Id];
            objc_autoreleasePoolPop(pool);
            image
        });
        {
            let mut s = st();
            s.images_pending.remove(&url);
            if s.images.len() >= IMAGE_CACHE_LIMIT {
                for (_, ptr) in s.images.drain() {
                    if ptr != 0 {
                        msg![(); ptr as Id, c"release"];
                    }
                }
            }
            s.images.insert(url, image as usize);
        }
        if !REDRAW_PENDING.swap(true, Relaxed) {
            on_main(c"redraw:");
        }
    }
}

/// Адрес обложки покрупнее — для страницы трека.
fn big_thumb(thumb: &str) -> String {
    thumb.replace("=w120-h120", "=w600-h600").replace("/mqdefault.jpg", "/hqdefault.jpg")
}

/// Фон окна в цветах обложки: картинка сжимается до нескольких точек и растягивается на всё
/// окно — выходит плавный перелив её цветов. Он полупрозрачен, так что под ним по-прежнему
/// видно размытое содержимое за окном, а стеклянные панели преломляют уже цветной фон.
fn update_tint(image: Id) {
    if SHOWN_TINT.swap(image, Relaxed) == image {
        return;
    }
    const SIDE: f64 = 5.0;
    let all = Rect { x: 0.0, y: 0.0, w: SIDE, h: SIDE };
    let small = msg![Id; msg![Id; cls(c"NSImage"), c"alloc"], c"initWithSize:", Size { w: SIDE, h: SIDE } => Size];
    msg![(); small, c"lockFocus"];
    msg![(); msg![Id; cls(c"NSGraphicsContext"), c"currentContext"], c"setImageInterpolation:", 3 => usize];
    msg![(); image, c"drawInRect:fromRect:operation:fraction:",
        all => Rect, Rect { x: 0.0, y: 0.0, w: 0.0, h: 0.0 } => Rect, 2 => usize, 1.0 => f64];
    // Светлая обложка не должна съесть белый текст.
    msg![(); msg![Id; cls(c"NSColor"), c"colorWithWhite:alpha:", 0.0 => f64, 0.15 => f64], c"set"];
    unsafe { NSRectFillUsingOperation(all, 2) };
    msg![(); small, c"unlockFocus"];
    let layer = msg![Id; ui().tint, c"layer"];
    let fade = msg![Id; cls(c"CATransition"), c"animation"];
    msg![(); fade, c"setDuration:", 0.7 => f64];
    msg![(); layer, c"addAnimation:forKey:", fade => Id, ns("fade") => Id];
    msg![(); layer, c"setContents:", small => Id];
    msg![(); small, c"release"];
}

fn update_cover() {
    let thumb = st().current().map(|t| t.thumb.clone());
    let Some(thumb) = thumb else { return };
    let image = image_for(&thumb);
    if !image.is_null() {
        update_tint(image);
    }
    if !image.is_null() && SHOWN_COVER.swap(image, Relaxed) != image {
        msg![(); ui().cover, c"setImage:", image => Id];
    }
    if NP_OPEN.load(Relaxed) {
        // Пока крупная обложка грузится, показываем мелкую.
        let big = image_for(&big_thumb(&thumb));
        let shown = if big.is_null() { image } else { big };
        if !shown.is_null() && SHOWN_BIG_COVER.swap(shown, Relaxed) != shown {
            msg![(); ui().np_cover, c"setImage:", shown => Id];
        }
    }
}

/// Показать или скрыть большую страницу трека.
fn show_now_playing(open: bool) {
    let u = ui();
    NP_OPEN.store(open, Relaxed);
    msg![(); u.np, c"setHidden:", !open => bool];
    msg![(); u.scroll, c"setHidden:", open => bool];
    refresh_ui();
}

extern "C" fn on_redraw(_: Id, _: Sel, _: Id) {
    REDRAW_PENDING.store(false, Relaxed);
    msg![(); ui().table, c"setNeedsDisplay:", true => bool];
    update_cover();
}

// ---------- воспроизведение ----------

fn update_now_playing() {
    let (t, playing) = {
        let s = st();
        let Some(t) = s.current().cloned() else { return };
        (t, s.playing)
    };
    let num = |v: f64| msg![Id; cls(c"NSNumber"), c"numberWithDouble:", v => f64];
    let info = msg![Id; cls(c"NSMutableDictionary"), c"dictionary"];
    let set = |val: Id, key: Id| msg![(); info, c"setObject:forKey:", val => Id, key => Id];
    unsafe {
        set(ns(&t.title), MPMediaItemPropertyTitle);
        set(ns(&t.artist), MPMediaItemPropertyArtist);
        if t.dur > 0 {
            set(num(t.dur as f64), MPMediaItemPropertyPlaybackDuration);
        }
        set(num(msg![CMTime; player(), c"currentTime"].secs()), MPNowPlayingInfoPropertyElapsedPlaybackTime);
        set(num(if playing { 1.0 } else { 0.0 }), MPNowPlayingInfoPropertyPlaybackRate);
    }
    let center = msg![Id; cls(c"MPNowPlayingInfoCenter"), c"defaultCenter"];
    msg![(); center, c"setNowPlayingInfo:", info => Id];
    msg![(); center, c"setPlaybackState:", if playing { 1 } else { 2 } => usize];
}

/// Элемент плеера из локального файла, с подключённым эквалайзером.
fn make_item(path: &str) -> Id {
    let url = msg![Id; cls(c"NSURL"), c"fileURLWithPath:", ns(path) => Id];
    let asset = msg![Id; cls(c"AVURLAsset"), c"URLAssetWithURL:options:", url => Id, null_mut() => Id];
    let item = msg![Id; cls(c"AVPlayerItem"), c"playerItemWithAsset:", asset => Id];
    eq::attach(item, asset);
    item
}

fn seek_exact(p: Id, secs: f64) {
    let zero = CMTime::from_secs(0.0);
    msg![(); p, c"seekToTime:toleranceBefore:toleranceAfter:",
        CMTime::from_secs(secs) => CMTime, zero => CMTime, zero => CMTime];
}

fn clear_player(p: Id) {
    msg![(); p, c"pause"];
    msg![(); p, c"replaceCurrentItemWithPlayerItem:", null_mut() => Id];
}

fn stop_handover_timer() {
    let timer = HANDOVER_TIMER.swap(null_mut(), Relaxed);
    if !timer.is_null() {
        msg![(); timer, c"invalidate"];
    }
}

/// Скачать трек целиком (yt-dlp, несколько секунд) — в фоне.
fn resolve_async(id: String) {
    {
        let mut s = st();
        if s.file(&id).is_some() || s.resolving.contains(&id) || s.failed.contains(&id) {
            return;
        }
        s.resolving.insert(id.clone());
    }
    std::thread::spawn(move || {
        let result = api::download(&id);
        {
            let mut s = st();
            s.resolving.remove(&id);
            match result {
                Ok((path, duration)) => {
                    // Точная длительность от yt-dlp: без неё конец трека определялся бы по
                    // длине файла, которую плеер для этого формата завышает (хвост тишины).
                    if duration > 0 {
                        for t in s.queue.iter_mut().filter(|t| t.id == id) {
                            t.dur = duration;
                        }
                        s.durations.insert(id.clone(), duration);
                    }
                    s.files.insert(id, path);
                }
                Err(e) => {
                    if debug() {
                        eprintln!("resolve {id}: {e}");
                    }
                    if s.want.as_deref() == Some(&id) {
                        s.want = None;
                        if s.interim.is_none() {
                            s.playing = false;
                        }
                        s.status = e;
                    }
                    s.failed.insert(id);
                }
            }
        }
        poke();
    });
}

/// Начало трека (доли секунды), чтобы он заиграл сразу.
fn quick_async(id: String) {
    std::thread::spawn(move || {
        let Some(stream) = api::quick_stream(&id) else {
            if debug() {
                eprintln!("quick start unavailable for {id}");
            }
            return;
        };
        {
            let mut s = st();
            if s.want.as_deref() != Some(&id) || s.interim.is_some() {
                return;
            }
            s.quick.insert(id, stream);
        }
        poke();
    });
}

fn start(path: &str) {
    if debug() {
        eprintln!("start {}", if path.contains("/start-") { "quick (first minute)" } else { "full track" });
    }
    let p = player();
    let at = st().start_at.take();
    msg![(); p, c"replaceCurrentItemWithPlayerItem:", make_item(path) => Id];
    if let Some(at) = at {
        seek_exact(p, at);
    }
    msg![(); p, c"play"];
    {
        let mut s = st();
        s.playing = true;
        s.status.clear();
    }
    update_now_playing();
}

/// Трек скачан целиком, а его начало уже играет: запасной плеер встаёт на паузу чуть впереди
/// текущей позиции и включается ровно в тот момент, когда активный до неё дойдёт.
fn begin_handover(path: &str) {
    let target = msg![CMTime; player(), c"currentTime"].secs() + 0.5;
    let b = standby();
    msg![(); b, c"replaceCurrentItemWithPlayerItem:", make_item(path) => Id];
    msg![(); b, c"pause"];
    seek_exact(b, target);
    st().handover = Some(target);
    stop_handover_timer();
    let timer = msg![Id; cls(c"NSTimer"), c"scheduledTimerWithTimeInterval:target:selector:userInfo:repeats:",
        0.01 => f64, ui().delegate => Id, sel(c"onHandover:") => Sel, null_mut() => Id, true => bool];
    HANDOVER_TIMER.store(timer, Relaxed);
}

/// Подмена плееров без щелчка: запасному назначается точный момент по системным часам,
/// в который он должен оказаться на той же позиции, что и активный. В этот момент оба
/// играют один и тот же звук в такт, и активный просто выключается.
extern "C" fn on_handover(_: Id, _: Sel, _: Id) {
    let (active, playing, switch_at) = {
        let s = st();
        (s.handover.is_some(), s.playing, s.switch_at)
    };
    if !active {
        stop_handover_timer();
        return;
    }
    let (a, b) = (player(), standby());
    let swap = |keep_playing: bool| {
        if !keep_playing {
            msg![(); b, c"pause"];
        }
        // Запасной плеер до этого момента играл беззвучно: звук переходит к нему в тот же миг,
        // когда активный выключается, поэтому два потока не складываются и громкость не скачет.
        msg![(); b, c"setVolume:", msg![f32; a, c"volume"] => f32];
        clear_player(a);
        ACTIVE.store(1 - ACTIVE.load(Relaxed), Relaxed);
        {
            let mut s = st();
            s.handover = None;
            s.switch_at = None;
            s.interim = None;
        }
        stop_handover_timer();
        update_now_playing();
    };
    if let Some(at) = switch_at {
        if std::time::Instant::now() >= at {
            swap(playing);
            if debug() {
                eprintln!("handover done at {:.2}", msg![CMTime; player(), c"currentTime"].secs());
            }
        }
        return;
    }
    let item = msg![Id; b, c"currentItem"];
    let status = if item.is_null() { 2 } else { msg![isize; item, c"status"] };
    if status == 2 {
        // Скачанный файл не открылся: доигрываем, что есть.
        {
            let mut s = st();
            s.handover = None;
            s.switch_at = None;
        }
        stop_handover_timer();
        clear_player(b);
        return;
    }
    if status != 1 || !msg![bool; item, c"isPlaybackLikelyToKeepUp"] {
        return; // запасной плеер ещё готовится
    }
    if !playing {
        seek_exact(b, msg![CMTime; a, c"currentTime"].secs());
        swap(false);
        return;
    }
    const LEAD: f64 = 0.3;
    let (now, position) = unsafe { (CMClockGetTime(CMClockGetHostTimeClock()), msg![CMTime; a, c"currentTime"].secs()) };
    let start = CMTime { value: now.value + (LEAD * now.timescale as f64) as i64, ..now };
    // Таймер подмены может опоздать (главный поток занят) — без этого оба плеера какое-то время
    // звучали бы вместе, то есть заметно громче.
    msg![(); b, c"setVolume:", 0.0f32 => f32];
    msg![(); b, c"setRate:time:atHostTime:", 1.0 => f32, CMTime::from_secs(position + LEAD) => CMTime, start => CMTime];
    st().switch_at = Some(std::time::Instant::now() + std::time::Duration::from_secs_f64(LEAD));
}

fn play_index(i: usize) {
    let (id, need_quick) = {
        let mut s = st();
        if i >= s.queue.len() {
            return;
        }
        let id = s.queue[i].id.clone();
        s.heard.retain(|h| *h != id);
        s.heard.push_back(id.clone());
        if s.heard.len() > 300 {
            s.heard.pop_front();
        }
        if s.file(&id).is_none() && offline::has(&id) {
            // Офлайн-копия: играет сразу и без сети.
            s.files.insert(id.clone(), offline::path(&id).to_string_lossy().into_owned());
            let duration = offline::duration(&id);
            if duration > 0 {
                s.durations.insert(id.clone(), duration);
            }
        }
        if let Some(&duration) = s.durations.get(&id) {
            s.queue[i].dur = duration;
        }
        s.pos = i;
        s.started = true;
        s.playing = true;
        s.interim = None;
        s.handover = None;
        s.switch_at = None;
        s.start_at = None;
        s.quick.clear();
        s.failed.remove(&id);
        s.want = Some(id.clone());
        s.status = tr("Загрузка трека…", "Loading track…").into();
        let ready = s.file(&id).is_some();
        (id, !ready)
    };
    stop_handover_timer();
    clear_player(player());
    clear_player(standby());
    let u = ui();
    msg![(); u.seek, c"setDoubleValue:", 0.0 => f64];
    set_text(u.t_cur, "0:00");
    if need_quick && std::env::var_os("YTM_NOQUICK").is_none() {
        quick_async(id.clone());
    }
    resolve_async(id);
    refresh_ui();
}

/// Один трек + автоочередь из похожей музыки.
fn start_radio(t: Track) {
    let (id, generation) = {
        let mut s = st();
        s.radio_gen += 1;
        s.queue = vec![t.clone()];
        s.queue_page = None;
        s.unshuffled = None;
        s.touch(false);
        (t.id, s.radio_gen)
    };
    std::thread::spawn(move || {
        let tracks = api::radio(&id);
        {
            let mut s = st();
            if s.radio_gen == generation {
                for t in tracks.unwrap_or_default() {
                    if t.liked {
                        s.liked.insert(t.id.clone());
                    }
                    if !s.queue.iter().any(|q| q.id == t.id) {
                        s.queue.push(t);
                    }
                }
                s.touch(false);
            }
        }
        poke();
    });
    play_index(0);
}

/// Собственное перемешивание.
/// 1. Честная случайная перестановка (Фишер — Йетс) на системном генераторе случайных чисел.
/// 2. Треки каждого исполнителя расставляются по очереди равномерно, со случайным сдвигом
///    и небольшим разбросом: один исполнитель не идёт пачкой, но и узора не слышно.
/// 3. То, что играло недавно, уходит во вторую половину очереди.
fn shuffle_tracks(tracks: &mut [Track], heard: &VecDeque<String>) {
    let n = tracks.len();
    if n < 2 {
        return;
    }
    for i in (1..n).rev() {
        tracks.swap(i, rnd(i + 1));
    }
    let mut groups: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, t) in tracks.iter().enumerate() {
        let artist = t.artist.trim().to_lowercase();
        groups.entry(if artist.is_empty() { t.id.clone() } else { artist }).or_default().push(i);
    }
    let mut key = vec![0.0f64; n];
    for members in groups.values() {
        let count = members.len() as f64;
        let phase = rnd_unit() / count;
        for (j, &i) in members.iter().enumerate() {
            key[i] = phase + (j as f64 + (rnd_unit() - 0.5) * 0.4) / count;
        }
    }
    let recent: HashSet<&str> = heard.iter().rev().take(n / 2).map(|s| s.as_str()).collect();
    for (i, t) in tracks.iter().enumerate() {
        if recent.contains(t.id.as_str()) {
            key[i] += 10.0; // заведомо дальше любого свежего трека
        }
    }
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|a, b| key[*a].total_cmp(&key[*b]));
    let sorted: Vec<Track> = order.into_iter().map(|i| tracks[i].clone()).collect();
    tracks.clone_from_slice(&sorted);
    // 4. Оставшихся соседей одного исполнителя разводим, не смешивая свежее с недавно игравшим.
    let fresh = tracks.iter().filter(|t| !recent.contains(t.id.as_str())).count();
    drop(recent);
    let (head, tail) = tracks.split_at_mut(fresh);
    separate_artists(head);
    separate_artists(tail);
}

fn same_artist(a: &Track, b: &Track) -> bool {
    let (x, y) = (a.artist.trim(), b.artist.trim());
    !x.is_empty() && x.to_lowercase() == y.to_lowercase()
}

/// Если два трека одного исполнителя оказались рядом, второй меняется местами с ближайшим
/// чужим треком дальше по списку, а если таких уже нет — переставляется назад, между чужими.
fn separate_artists(tracks: &mut [Track]) {
    for i in 1..tracks.len() {
        if !same_artist(&tracks[i], &tracks[i - 1]) {
            continue;
        }
        if let Some(j) = (i + 1..tracks.len()).find(|&j| !same_artist(&tracks[j], &tracks[i - 1])) {
            tracks[i..=j].rotate_right(1);
        } else if let Some(p) = (0..i).find(|&p| {
            !same_artist(&tracks[p], &tracks[i]) && (p == 0 || !same_artist(&tracks[p - 1], &tracks[i]))
        }) {
            tracks[p..=i].rotate_right(1);
        }
    }
}

/// Плейлист или альбом: в очередь идут все треки страницы, играем с выбранного.
fn play_collection(row: usize) {
    let pos = {
        let mut s = st();
        let track = |r: &Row| if let Row::Track(t) = r { Some(t.clone()) } else { None };
        let rows = s.rows();
        if row >= rows.len() {
            return;
        }
        let mut pos = rows[..row].iter().filter_map(track).count();
        let mut tracks: Vec<Track> = rows.iter().filter_map(track).collect();
        s.unshuffled = None;
        // Плейлист может ещё догружаться: остальные треки попадут в очередь по мере загрузки.
        s.queue_page = s.stacks.get(s.tab).and_then(|stack| stack.last()).map(|p| p.id);
        if s.shuffle && pos < tracks.len() {
            // Выбранный трек играет первым, остальные — в случайном порядке.
            s.unshuffled = Some(tracks.clone());
            let chosen = tracks.remove(pos);
            shuffle_tracks(&mut tracks, &s.heard);
            tracks.insert(0, chosen);
            pos = 0;
        }
        s.queue = tracks;
        s.radio_gen += 1; // отменяем дозагрузку радио от прошлого трека
        s.touch(false);
        pos
    };
    play_index(pos);
}

fn toggle_shuffle() {
    {
        let mut s = st();
        s.shuffle = !s.shuffle;
        if s.shuffle {
            // Перемешиваем только то, что ещё впереди.
            let from = if s.started { s.pos + 1 } else { 0 };
            if from < s.queue.len() {
                s.unshuffled = Some(s.queue.clone());
                let s = &mut *s;
                shuffle_tracks(&mut s.queue[from..], &s.heard);
            }
        } else if let Some(original) = s.unshuffled.take() {
            let current = s.current().map(|t| t.id.clone());
            s.pos = current.and_then(|id| original.iter().position(|t| t.id == id)).unwrap_or(0);
            s.queue = original;
        }
        s.touch(false);
        let on = s.shuffle;
        drop(s);
        save_pref("shuffle", on as u8 as f64);
    }
    refresh_ui();
}

/// Следующий трек. `auto` — трек доиграл сам (тогда учитывается повтор одного трека).
fn advance(auto: bool) {
    if debug() {
        eprintln!("advance auto={auto}");
    }
    let (repeat, next) = {
        let mut s = st();
        let next = if s.pos + 1 < s.queue.len() {
            Some(s.pos + 1)
        } else if s.repeat == 1 && !s.queue.is_empty() {
            if s.shuffle && s.queue.len() > 2 {
                // Новый круг — новый порядок, и не с только что игравшего трека.
                let last = s.queue[s.pos].id.clone();
                let s = &mut *s;
                shuffle_tracks(&mut s.queue, &VecDeque::new());
                if s.queue[0].id == last {
                    let j = 1 + rnd(s.queue.len() - 1);
                    s.queue.swap(0, j);
                }
                s.touch(false);
            }
            Some(0)
        } else {
            None
        };
        (s.repeat, next)
    };
    if auto && repeat == 2 {
        seek_exact(player(), 0.0);
        msg![(); player(), c"play"];
        update_now_playing();
        return;
    }
    match next {
        Some(i) => play_index(i),
        None => {
            st().playing = false;
            msg![(); player(), c"pause"];
            refresh_ui();
        }
    }
}

fn toggle() {
    if debug() {
        eprintln!("toggle");
    }
    if msg![Id; player(), c"currentItem"].is_null() {
        let restart = {
            let s = st();
            (s.want.is_none() && !s.queue.is_empty()).then_some(s.pos)
        };
        if let Some(i) = restart {
            play_index(i);
        }
        return;
    }
    let playing = {
        let mut s = st();
        s.playing = !s.playing;
        s.playing
    };
    if playing {
        msg![(); player(), c"play"];
    } else {
        msg![(); player(), c"pause"];
    }
    update_now_playing();
    refresh_ui();
}

fn previous() {
    let cur = msg![CMTime; player(), c"currentTime"].secs();
    let pos = st().pos;
    if cur > 3.0 || pos == 0 {
        seek_to(0.0);
    } else {
        play_index(pos - 1);
    }
}

/// Предыдущий трек без оговорок (для свайпа): `previous` сначала возвращает к началу текущего.
fn step_back() {
    let pos = st().pos;
    if pos == 0 { seek_to(0.0) } else { play_index(pos - 1) }
}

fn seek_to(secs: f64) {
    // С быстрой ссылки далеко не перемотать: ждём полный поток и начинаем с нужного места.
    let wait_full = {
        let mut s = st();
        match s.interim.take() {
            Some(id) => {
                s.handover = None;
        s.switch_at = None;
                s.start_at = Some(secs);
                s.want = Some(id);
                s.status = tr("Загрузка трека…", "Loading track…").into();
                true
            }
            None => false,
        }
    };
    if wait_full {
        stop_handover_timer();
        clear_player(player());
        clear_player(standby());
        refresh_ui();
    } else {
        msg![(); player(), c"seekToTime:", CMTime::from_secs(secs) => CMTime];
        update_now_playing();
    }
}

// ---------- навигация ----------

fn library_rows() -> Option<(Vec<Row>, Option<String>)> {
    // Сохранённое на диск показываем первым: оно доступно и без сети, и без входа.
    let mut rows = Vec::new();
    let saved = offline::links();
    if !saved.is_empty() {
        rows.push(Row::Header(tr("Офлайн", "Offline").into()));
        rows.extend(saved);
    }
    if !api::logged_in() {
        rows.push(Row::Login);
        return Some((rows, None));
    }
    let Some((playlists, _)) = api::browse("FEmusic_liked_playlists") else {
        return if rows.is_empty() { None } else { Some((rows, None)) };
    };
    let link = |id: &str, title: &str| Row::Link { id: id.into(), title: title.into(), sub: String::new(), thumb: String::new() };
    rows.extend([
        Row::Header(tr("Медиатека", "Library").into()),
        link("FEmusic_liked_videos", tr("Треки", "Songs")),
        link("FEmusic_liked_albums", tr("Альбомы", "Albums")),
        link("FEmusic_library_corpus_track_artists", tr("Исполнители", "Artists")),
        Row::Header(tr("Плейлисты", "Playlists").into()),
    ]);
    rows.extend(playlists.into_iter().filter(|r| matches!(r, Row::Link { .. })));
    Some((rows, None))
}

/// Строка-действие «сохранить для офлайна» / «удалить офлайн-копию» для плейлиста.
fn offline_action(playlist: &str) -> Row {
    if offline::is_saved(playlist) {
        Row::Action {
            id: format!("unsave:{playlist}"),
            title: tr("✕  Удалить офлайн-копию", "✕  Remove offline copy").into(),
            sub: tr("Файлы будут стёрты с диска", "The files will be deleted from disk").into(),
        }
    } else {
        Row::Action {
            id: format!("save:{playlist}"),
            title: tr("↓  Сохранить для офлайна", "↓  Save for offline").into(),
            sub: tr("Скачать все треки на этот Mac", "Download every track to this Mac").into(),
        }
    }
}

/// Двойной клик по строке-действию.
fn run_action(action: &str) {
    let Some((kind, playlist)) = action.split_once(':') else { return };
    let playlist = playlist.to_string();
    let title = {
        let s = st();
        s.rows().iter().find_map(|r| if let Row::Header(t) = r { Some(t.clone()) } else { None }).unwrap_or_default()
    };
    if kind == "save" {
        let id = playlist.clone();
        std::thread::spawn(move || {
            offline::save(id, title, |message| {
                st().status = message;
                poke();
            });
            // Медиатеку перечитаем при следующем открытии: там появится раздел «Офлайн».
            st().library_stale = true;
        });
    } else {
        offline::remove(&playlist);
        let mut s = st();
        s.library_stale = true;
        s.status = tr("Офлайн-копия удалена", "Offline copy removed").into();
        drop(s);
    }
    // Меняем строку-действие на противоположную.
    std::thread::spawn(move || {
        // Индекс обновляется в начале сохранения; даём ему секунду.
        for _ in 0..20 {
            std::thread::sleep(std::time::Duration::from_millis(250));
            let row = offline_action(&playlist);
            let mut s = st();
            let mut changed = false;
            for page in s.stacks.iter_mut().flatten() {
                for r in page.rows.iter_mut() {
                    if let (Row::Action { id, .. }, Row::Action { id: new_id, .. }) = (&*r, &row) {
                        if id.ends_with(&playlist) && id != new_id {
                            *r = row.clone();
                            changed = true;
                        }
                    }
                }
            }
            if changed {
                s.touch(false);
                drop(s);
                poke();
                return;
            }
        }
    });
    refresh_ui();
}

/// Какие треки страницы отмечены «Нравится» (на странице понравившегося — все).
fn liked_ids(rows: &[Row], all: bool) -> Vec<String> {
    rows.iter()
        .filter_map(|r| match r {
            Row::Track(t) if all || t.liked => Some(t.id.clone()),
            _ => None,
        })
        .collect()
}

/// Загрузить страницу в фоне. `root` — заменить содержимое вкладки, иначе открыть «вглубь».
/// Первая порция показывается сразу, остальное длинного плейлиста дописывается следом.
fn open_page(tab: usize, id: String, title: String, root: bool) {
    let generation = {
        let mut s = st();
        s.nav_gen += 1;
        s.status = tr("Загрузка…", "Loading…").into();
        s.nav_gen
    };
    refresh_ui();
    std::thread::spawn(move || {
        let loaded = match id.as_str() {
            "@library" => library_rows(),
            "@search" => api::search(&title).map(|rows| (rows, None)),
            _ if id.starts_with("@offline:") => offline::rows(&id["@offline:".len()..]).map(|rows| (rows, None)),
            _ => api::browse(&id),
        };
        let liked_page = id == "VLLM";
        let mut more = None;
        {
            let mut s = st();
            if s.nav_gen == generation {
                match loaded {
                    Some((mut rows, token)) if !rows.is_empty() => {
                        let ids = liked_ids(&rows, liked_page);
                        s.liked.extend(ids);
                        let offline_page = id.strip_prefix("@offline:");
                        let collection = api::is_collection(&id) || offline_page.is_some();
                        if !root {
                            rows.insert(0, Row::Header(title));
                            // Плейлисты и альбомы можно сохранить на диск (кроме служебного списка «Треки»).
                            if collection && id != "FEmusic_liked_videos" {
                                rows.insert(1, offline_action(offline_page.unwrap_or(&id)));
                            }
                        }
                        s.page_seq += 1;
                        let page = Page { id: s.page_seq, rows, collection };
                        more = token.map(|t| (page.id, t));
                        if root { s.stacks[tab] = vec![page] } else { s.stacks[tab].push(page) }
                        s.status.clear();
                        s.touch(true);
                    }
                    Some(_) => s.status = tr("Здесь пусто", "Nothing here").into(),
                    None => s.status = tr("Нет связи с YouTube Music", "Cannot reach YouTube Music").into(),
                }
            }
        }
        poke();
        let Some((page_id, mut token)) = more else { return };
        for _ in 0..40 {
            let Some((rows, next)) = api::browse_more(&token) else { break };
            if rows.is_empty() {
                break;
            }
            {
                let mut s = st();
                let ids = liked_ids(&rows, liked_page);
                s.liked.extend(ids);
                if s.queue_page == Some(page_id) {
                    let s = &mut *s;
                    for t in rows.iter().filter_map(|r| if let Row::Track(t) = r { Some(t) } else { None }) {
                        if s.queue.iter().any(|q| q.id == t.id) {
                            continue;
                        }
                        if let Some(original) = &mut s.unshuffled {
                            original.push(t.clone());
                        }
                        if s.shuffle {
                            // Новые треки вмешиваются в ещё не сыгранную часть очереди.
                            let from = (s.pos + 1).min(s.queue.len());
                            let at = from + rnd(s.queue.len() - from + 1);
                            s.queue.insert(at, t.clone());
                        } else {
                            s.queue.push(t.clone());
                        }
                    }
                }
                let Some(page) = s.stacks[tab].iter_mut().find(|p| p.id == page_id) else { return };
                page.rows.extend(rows);
                s.touch(false);
            }
            poke();
            match next {
                Some(next) => token = next,
                None => break,
            }
        }
    });
}

fn load_root(tab: usize) {
    match tab {
        HOME => open_page(HOME, "FEmusic_home".into(), String::new(), true),
        LIBRARY => open_page(LIBRARY, "@library".into(), String::new(), true),
        _ => refresh_ui(),
    }
}

fn select_tab(tab: usize) {
    let empty = {
        let mut s = st();
        s.tab = tab;
        s.touch(true);
        if tab == LIBRARY && std::mem::take(&mut s.library_stale) {
            s.stacks[LIBRARY].clear();
        }
        tab != QUEUE && tab != SEARCH && s.stacks[tab].is_empty()
    };
    if empty { load_root(tab) } else { refresh_ui() }
}

// ---------- интерфейс ----------

fn tint(button: Id, on: bool) {
    let color = if on { msg![Id; cls(c"NSColor"), c"controlAccentColor"] } else { null_mut() };
    msg![(); button, c"setContentTintColor:", color => Id];
}

/// Сердечко: красное и закрашенное, когда трек нравится.
fn show_like(button: Id, liked: bool) {
    msg![(); button, c"setImage:", symbol(if liked { "heart.fill" } else { "heart" }) => Id];
    let color = if liked { msg![Id; cls(c"NSColor"), c"systemRedColor"] } else { null_mut() };
    msg![(); button, c"setContentTintColor:", color => Id];
}

fn refresh_ui() {
    let u = ui();
    // Что делать с плеером: запустить полный поток, быструю ссылку либо начать подмену.
    enum Go {
        Full(String),
        Quick(String),
        Upgrade(String),
        Nothing,
    }
    let go = {
        let mut s = st();
        match s.want.clone() {
            Some(id) => {
                if let Some(stream) = s.file(&id) {
                    s.want = None;
                    if s.interim.as_deref() == Some(&id) { Go::Upgrade(stream) } else { Go::Full(stream) }
                } else if s.interim.is_none() && s.start_at.is_none() {
                    match s.quick.remove(&id) {
                        Some(file) => {
                            s.interim = Some(id);
                            Go::Quick(file)
                        }
                        None => Go::Nothing,
                    }
                } else {
                    Go::Nothing
                }
            }
            None => Go::Nothing,
        }
    };
    match &go {
        Go::Full(stream) | Go::Quick(stream) => start(stream),
        Go::Upgrade(stream) => begin_handover(stream),
        Go::Nothing => {}
    }

    let (track, status, playing, tab, can_back, liked, shuffle, repeat, autoplay, next, ver, scroll_top) = {
        let mut s = st();
        let track = s.current().cloned();
        let autoplay = s.autoplay && s.tab == SEARCH && !s.stacks[SEARCH].is_empty();
        if autoplay {
            s.autoplay = false;
        }
        let next = if s.started && s.want.is_none() { s.queue.get(s.pos + 1).map(|t| t.id.clone()) } else { None };
        let can_back = s.tab != QUEUE && s.stacks[s.tab].len() > 1;
        let liked = track.as_ref().is_some_and(|t| s.liked.contains(&t.id));
        let scroll_top = std::mem::take(&mut s.scroll_top);
        (track, s.status.clone(), s.playing, s.tab, can_back, liked, s.shuffle, s.repeat, autoplay, next, s.rows_ver, scroll_top)
    };
    // Таблицу перечитываем, только если список действительно изменился.
    if SHOWN_ROWS.swap(ver, Relaxed) != ver {
        msg![(); u.table, c"reloadData"];
        if scroll_top {
            msg![(); u.table, c"scrollRowToVisible:", 0 => isize];
        }
    } else {
        msg![(); u.table, c"setNeedsDisplay:", true => bool];
    }
    msg![(); u.tabs, c"setSelectedSegment:", tab as isize => isize];
    let np_open = NP_OPEN.load(Relaxed);
    msg![(); u.back, c"setEnabled:", can_back || np_open => bool];
    if np_open {
        let (upcoming, saved) = {
            let s = st();
            let upcoming = if s.started { s.queue.get(s.pos + 1).map(|t| format!("{} — {}", t.title, t.artist)) } else { None };
            (upcoming, track.as_ref().is_some_and(|t| offline::has(&t.id)))
        };
        set_text(u.np_title, track.as_ref().map_or("", |t| &t.title));
        set_text(u.np_artist, track.as_ref().map_or("", |t| &t.artist));
        set_text(u.np_next, &upcoming.map_or(String::new(), |n| format!("{}: {n}", tr("Далее", "Up next"))));
        msg![(); u.np_save, c"setImage:", symbol(if saved { "checkmark.circle.fill" } else { "arrow.down.circle" }) => Id];
        tint(u.np_save, saved);
        let lyrics = LYRICS_OPEN.load(Relaxed);
        msg![(); u.np_lyrics, c"setHidden:", !lyrics => bool];
        msg![(); u.np_cover, c"setHidden:", lyrics => bool];
        tint(u.np_lyrics_btn, lyrics);
        if lyrics {
            if let Some(t) = &track {
                load_lyrics(t);
            }
            let (lines, synced, ver) = {
                let s = st();
                (s.lyrics.clone(), s.lyrics_synced, s.lyrics_ver)
            };
            if SHOWN_LYRICS.swap(ver, Relaxed) != ver {
                show_lyrics(&lines, synced);
            }
            sync_lyrics();
        }
    }
    match &track {
        Some(t) => {
            set_text(u.title, &t.title);
            set_text(u.artist, &t.artist);
            if t.dur > 0 {
                set_text(u.t_dur, &fmt_time(t.dur as f64));
            }
        }
        None => {
            set_text(u.title, tr("Ничего не играет", "Nothing is playing"));
            set_text(u.artist, tr("Двойной клик по треку — включить", "Double-click a track to play"));
        }
    }
    set_text(u.status, &status);
    msg![(); u.play_btn, c"setImage:", symbol(if playing { "pause.fill" } else { "play.fill" }) => Id];
    show_like(u.like_btn, liked);
    show_like(u.np_like, liked);
    tint(u.shuffle_btn, shuffle);
    msg![(); u.repeat_btn, c"setImage:", symbol(if repeat == 2 { "repeat.1" } else { "repeat" }) => Id];
    tint(u.repeat_btn, repeat != 0);
    update_cover();
    if let Some(id) = next {
        resolve_async(id); // следующий трек готовим заранее, чтобы не было паузы
    }
    if autoplay {
        let first = st().row(0);
        if let Some(Row::Track(t)) = first {
            start_radio(t);
            if std::env::var_os("YTM_NP").is_some() {
                show_now_playing(true);
            }
        }
    }
}

extern "C" fn on_refresh(_: Id, _: Sel, _: Id) {
    refresh_ui();
}

extern "C" fn quit_after_last_window(_: Id, _: Sel, _: Id) -> bool {
    true
}

extern "C" fn row_count(_: Id, _: Sel, _: Id) -> isize {
    st().row_count() as isize
}

extern "C" fn row_height(_: Id, _: Sel, _table: Id, row: isize) -> f64 {
    if st().is_header(row as usize) { 36.0 } else { 44.0 }
}

extern "C" fn row_selectable(_: Id, _: Sel, _table: Id, row: isize) -> bool {
    !st().is_header(row as usize)
}

extern "C" fn row_value(_: Id, _: Sel, _table: Id, column: Id, row: isize) -> Id {
    let (item, current) = {
        let s = st();
        let Some(item) = s.row(row as usize) else { return null_mut() };
        (item, s.current().map(|t| t.id.clone()))
    };
    if column == ui().art_column {
        return match &item {
            Row::Track(t) => image_for(&t.thumb),
            Row::Link { thumb, .. } => image_for(thumb),
            _ => null_mut(),
        };
    }
    // Две строки: крупная и мелкая серая. У заголовка первая строка — тонкий отступ сверху.
    let (line1, line2, big, small) = match item {
        Row::Header(title) => (String::new(), title, 4.0, 15.0),
        Row::Track(t) => {
            let mark = if current.as_deref() == Some(&t.id) { "▶ " } else { "" };
            let info = if t.dur > 0 { format!("{} · {}", t.artist, fmt_time(t.dur as f64)) } else { t.artist };
            (format!("{mark}{}", t.title), info, 13.0, 11.0)
        }
        Row::Link { title, sub, .. } => (format!("{title}  ›"), sub, 13.0, 11.0),
        Row::Action { title, sub, .. } => (title, sub, 13.0, 11.0),
        Row::Login => (
            tr("Войти в аккаунт Google  ›", "Sign in with Google  ›").to_string(),
            tr("Появятся ваши плейлисты, лайки и рекомендации", "Get your playlists, likes and recommendations").to_string(),
            13.0,
            11.0,
        ),
    };
    let header = big < 10.0;
    let (n1, n2) = (line1.encode_utf16().count(), line2.encode_utf16().count());
    let text = msg![Id; msg![Id; cls(c"NSMutableAttributedString"), c"alloc"],
        c"initWithString:", ns(&format!("{line1}\n{line2}")) => Id];
    let attr = |key: &str, value: Id, loc: usize, len: usize| {
        msg![(); text, c"addAttribute:value:range:", ns(key) => Id, value => Id, Range { loc, len } => Range]
    };
    let font = |size: f64, bold: bool| {
        if bold {
            msg![Id; cls(c"NSFont"), c"boldSystemFontOfSize:", size => f64]
        } else {
            msg![Id; cls(c"NSFont"), c"systemFontOfSize:", size => f64]
        }
    };
    attr("NSParagraphStyle", ui().para, 0, n1 + 1 + n2);
    attr("NSFont", font(big, false), 0, n1 + 1);
    attr("NSFont", font(small, header), n1 + 1, n2);
    let color = if header { c"labelColor" } else { c"secondaryLabelColor" };
    attr("NSColor", msg![Id; cls(c"NSColor"), color], n1 + 1, n2);
    msg![Id; text, c"autorelease"]
}

extern "C" fn on_search(_: Id, _: Sel, sender: Id) {
    let query = from_ns(msg![Id; sender, c"stringValue"]).trim().to_string();
    if !query.is_empty() {
        st().tab = SEARCH;
        open_page(SEARCH, "@search".into(), query, true);
    }
}

extern "C" fn on_focus_search(_: Id, _: Sel, _: Id) {
    msg![bool; ui().window, c"makeFirstResponder:", ui().search => Id];
}

extern "C" fn on_tab(_: Id, _: Sel, sender: Id) {
    if NP_OPEN.load(Relaxed) {
        show_now_playing(false);
    }
    select_tab(msg![isize; sender, c"selectedSegment"] as usize);
}

/// Загрузить текст песни, если он ещё не загружен для этого трека.
fn load_lyrics(track: &Track) {
    let note = |text: &str| vec![api::LyricLine { at: 0.0, text: text.to_string() }];
    {
        let mut s = st();
        if s.lyrics_id == track.id {
            return;
        }
        s.lyrics_id = track.id.clone();
        s.lyrics = note(tr("Загрузка текста…", "Loading lyrics…"));
        s.lyrics_synced = false;
        s.lyrics_ver += 1;
    }
    let track = track.clone();
    std::thread::spawn(move || {
        let found = api::lyrics(&track);
        if debug() {
            eprintln!("lyrics: {:?}", found.as_ref().map(|l| (l.lines.len(), l.synced)));
        }
        {
            let mut s = st();
            if s.lyrics_id != track.id {
                return;
            }
            match found {
                Some(found) => {
                    s.lyrics = found.lines;
                    s.lyrics_synced = found.synced;
                }
                None => s.lyrics = note(tr("Для этого трека текста нет", "No lyrics for this track")),
            }
            s.lyrics_ver += 1;
        }
        poke();
    });
}

fn lyric_color(current: bool) -> Id {
    msg![Id; cls(c"NSColor"), c"colorWithWhite:alpha:", 1.0 => f64, if current { 1.0 } else { 0.38 } => f64]
}

/// Вывести текст песни. Если у строк есть время, они приглушены (яркой будет та, что звучит),
/// по клику перематывают трек, а поля сверху и снизу позволяют любой строке встать в центр.
fn show_lyrics(lines: &[api::LyricLine], synced: bool) {
    let u = ui();
    let shown: Vec<&str> = lines.iter().map(|l| if synced && l.text.is_empty() { "♪" } else { l.text.as_str() }).collect();
    let text = shown.join("\n");
    let attributed = msg![Id; msg![Id; cls(c"NSMutableAttributedString"), c"alloc"], c"initWithString:", ns(&text) => Id];
    let attr = |key: &str, value: Id, loc: usize, len: usize| {
        msg![(); attributed, c"addAttribute:value:range:", ns(key) => Id, value => Id, Range { loc, len } => Range]
    };
    let total = text.encode_utf16().count();
    let para = msg![Id; cls(c"NSMutableParagraphStyle"), c"new"];
    msg![(); para, c"setAlignment:", ALIGN_CENTER => usize];
    msg![(); para, c"setParagraphSpacing:", if synced { 11.0 } else { 2.0 } => f64];
    let font = if synced {
        msg![Id; cls(c"NSFont"), c"systemFontOfSize:weight:", 16.0 => f64, 0.3 => f64]
    } else {
        msg![Id; cls(c"NSFont"), c"systemFontOfSize:", 15.0 => f64]
    };
    attr("NSParagraphStyle", para, 0, total);
    attr("NSFont", font, 0, total);
    attr("NSColor", lyric_color(!synced), 0, total);
    msg![(); para, c"release"];
    let mut marks = Vec::new();
    if synced {
        let mut loc = 0;
        for (i, line) in lines.iter().enumerate() {
            let len = shown[i].encode_utf16().count();
            attr("NSLink", ns(&i.to_string()), loc, len);
            marks.push((line.at, loc, len));
            loc += len + 1;
        }
    }
    msg![(); msg![Id; u.np_text, c"textStorage"], c"setAttributedString:", attributed => Id];
    msg![(); attributed, c"release"];
    let half = (msg![Rect; u.np_lyrics, c"frame"].h / 2.0 - 14.0).max(4.0);
    msg![(); u.np_text, c"setTextContainerInset:", Size { w: 0.0, h: if synced { half } else { 4.0 } } => Size];
    *LYRIC_MARKS.lock().unwrap() = marks;
    LYRIC_CUR.store(usize::MAX, Relaxed);
    *LYRIC_TOUCHED.lock().unwrap() = None;
    msg![(); u.np_text, c"scrollToBeginningOfDocument:", null_mut() => Id];
}

/// Подсветить строку, которая звучит сейчас, и плавно подвести её к середине.
fn sync_lyrics() {
    if !(NP_OPEN.load(Relaxed) && LYRICS_OPEN.load(Relaxed)) {
        return;
    }
    let marks = LYRIC_MARKS.lock().unwrap().clone();
    let p = player();
    if marks.is_empty() || msg![Id; p, c"currentItem"].is_null() {
        return;
    }
    // Чуть раньше времени: глаз успевает перейти на строку к её началу.
    let now = msg![CMTime; p, c"currentTime"].secs() + 0.2;
    let index = marks.iter().rposition(|m| m.0 <= now).unwrap_or(usize::MAX);
    let old = LYRIC_CUR.swap(index, Relaxed);
    if old == index {
        return;
    }
    if debug() {
        eprintln!("lyric line {index} at {:.1}", now - 0.2);
    }
    let u = ui();
    let storage = msg![Id; u.np_text, c"textStorage"];
    let paint = |line: usize, current: bool| {
        if let Some(&(_, loc, len)) = marks.get(line) {
            msg![(); storage, c"addAttribute:value:range:", ns("NSColor") => Id, lyric_color(current) => Id, Range { loc, len } => Range];
        }
    };
    msg![(); storage, c"beginEditing"];
    paint(old, false);
    paint(index, true);
    msg![(); storage, c"endEditing"];
    let touched = *LYRIC_TOUCHED.lock().unwrap();
    if touched.is_some_and(|at| at.elapsed().as_secs_f64() < 3.0) {
        return;
    }
    let clip = msg![Id; u.np_lyrics, c"contentView"];
    let visible = msg![Rect; clip, c"bounds"];
    let middle = match marks.get(index) {
        Some(&(_, loc, len)) => {
            let layout = msg![Id; u.np_text, c"layoutManager"];
            let glyphs = msg![Range; layout, c"glyphRangeForCharacterRange:actualCharacterRange:",
                Range { loc, len } => Range, null_mut() => *mut Range];
            let line = msg![Rect; layout, c"boundingRectForGlyphRange:inTextContainer:",
                glyphs => Range, msg![Id; u.np_text, c"textContainer"] => Id];
            line.y + line.h / 2.0 + msg![Point; u.np_text, c"textContainerOrigin"].y
        }
        None => 0.0, // до первой строки — начало текста
    };
    let limit = (msg![Rect; u.np_text, c"frame"].h - visible.h).max(0.0);
    let y = (middle - visible.h / 2.0).clamp(0.0, limit);
    if (y - visible.y).abs() < 1.0 {
        return;
    }
    let animation = cls(c"NSAnimationContext");
    msg![(); animation, c"beginGrouping"];
    msg![(); msg![Id; animation, c"currentContext"], c"setDuration:", if old == usize::MAX { 0.0 } else { 0.35 } => f64];
    msg![(); msg![Id; clip, c"animator"], c"setBoundsOrigin:", Point { x: visible.x, y } => Point];
    msg![(); animation, c"endGrouping"];
}

extern "C" fn on_lyrics_tick(_: Id, _: Sel, _: Id) {
    sync_lyrics();
}

/// Текст прокрутили руками — какое-то время не возвращаем его к текущей строке.
extern "C" fn on_lyrics_scroll(_: Id, _: Sel, _: Id) {
    *LYRIC_TOUCHED.lock().unwrap() = Some(std::time::Instant::now());
}

/// Клик по строке текста с таймингами: перемотать на неё.
extern "C" fn on_lyric_click(_: Id, _: Sel, _view: Id, link: Id, _at: usize) -> bool {
    let line = from_ns(msg![Id; link, c"description"]).parse::<usize>().ok();
    let at = line.and_then(|i| LYRIC_MARKS.lock().unwrap().get(i).map(|m| m.0));
    if let Some(at) = at {
        *LYRIC_TOUCHED.lock().unwrap() = None;
        seek_to(at);
        sync_lyrics();
    }
    true
}

extern "C" fn on_lyrics(_: Id, _: Sel, _: Id) {
    LYRICS_OPEN.store(!LYRICS_OPEN.load(Relaxed), Relaxed);
    if !NP_OPEN.load(Relaxed) {
        LYRICS_OPEN.store(true, Relaxed);
        show_now_playing(true);
        return;
    }
    refresh_ui();
}

extern "C" fn on_back(_: Id, _: Sel, _: Id) {
    if NP_OPEN.load(Relaxed) {
        show_now_playing(false);
        return;
    }
    {
        let mut s = st();
        let tab = s.tab;
        if tab != QUEUE && s.stacks[tab].len() > 1 {
            s.stacks[tab].pop();
            s.touch(true);
        }
    }
    refresh_ui();
}

extern "C" fn on_row(_: Id, _: Sel, _: Id) {
    let row = msg![isize; ui().table, c"clickedRow"];
    if row < 0 {
        return;
    }
    let row = row as usize;
    let (item, tab, collection) = {
        let s = st();
        let collection = s.tab != QUEUE && s.stacks[s.tab].last().is_some_and(|p| p.collection);
        (s.row(row), s.tab, collection)
    };
    let is_track = matches!(item, Some(Row::Track(_)));
    match item {
        Some(Row::Track(_)) if tab == QUEUE => play_index(row),
        Some(Row::Track(_)) if collection => play_collection(row),
        Some(Row::Track(t)) => start_radio(t),
        Some(Row::Link { id, title, .. }) => open_page(tab, id, title, false),
        Some(Row::Action { id, .. }) => run_action(&id),
        Some(Row::Login) => login::start(ui().delegate),
        _ => {}
    }
    if is_track {
        show_now_playing(true); // включили трек — проваливаемся на его страницу
    }
}

extern "C" fn on_now_playing(_: Id, _: Sel, _: Id) {
    if st().started {
        show_now_playing(!NP_OPEN.load(Relaxed));
    }
}

fn report(message: String) {
    st().status = message;
    poke();
}

/// Сохранить для офлайна строку списка: трек — в «Скачанные треки», плейлист или альбом — целиком.
fn save_row(row: Row) {
    match row {
        Row::Track(t) => {
            report(format!("{}: {}", tr("Скачиваю", "Downloading"), t.title));
            std::thread::spawn(move || {
                offline::save_track(t, report);
                st().library_stale = true;
            });
        }
        Row::Link { id, title, .. } if api::is_collection(&id) => {
            std::thread::spawn(move || {
                offline::save(id, title, report);
                st().library_stale = true;
            });
        }
        _ => report(tr("Это нельзя сохранить для офлайна", "This cannot be saved for offline").into()),
    }
}

/// Пункт контекстного меню: сохранить строку, по которой щёлкнули.
extern "C" fn on_save_row(_: Id, _: Sel, _: Id) {
    let row = msg![isize; ui().table, c"clickedRow"];
    let item = if row >= 0 { st().row(row as usize) } else { None };
    if let Some(item) = item {
        save_row(item);
    }
}

/// Меню и кнопка на странице трека: сохранить играющий трек.
extern "C" fn on_save_current(_: Id, _: Sel, _: Id) {
    let track = st().current().cloned();
    match track {
        Some(t) => save_row(Row::Track(t)),
        None => report(tr("Сначала включите трек", "Play a track first").into()),
    }
}

/// Меню: сохранить открытый плейлист или альбом.
extern "C" fn on_save_page(_: Id, _: Sel, _: Id) {
    let action = {
        let s = st();
        s.rows().iter().find_map(|r| match r {
            Row::Action { id, .. } if id.starts_with("save:") => Some(id.clone()),
            _ => None,
        })
    };
    match action {
        Some(id) => run_action(&id),
        None => report(tr("Откройте плейлист или альбом, который ещё не сохранён", "Open a playlist or album that is not saved yet").into()),
    }
}

/// Контекстное меню: поставить трек следующим в очереди.
extern "C" fn on_play_next(_: Id, _: Sel, _: Id) {
    let row = msg![isize; ui().table, c"clickedRow"];
    let item = if row >= 0 { st().row(row as usize) } else { None };
    let Some(Row::Track(t)) = item else { return };
    {
        let mut s = st();
        if s.queue.is_empty() {
            drop(s);
            start_radio(t);
            return;
        }
        let at = (s.pos + 1).min(s.queue.len());
        let title = t.title.clone();
        s.queue.insert(at, t);
        s.touch(false);
        s.status = format!("{}: {title}", tr("Следующим", "Up next"));
    }
    refresh_ui();
}

extern "C" fn on_login(_: Id, _: Sel, _: Id) {
    login::start(ui().delegate);
}

/// Вход выполнен: закрываем окно входа и показываем медиатеку.
extern "C" fn on_login_done(_: Id, _: Sel, _: Id) {
    login::close();
    {
        let mut s = st();
        s.stacks[HOME].clear();
        s.stacks[LIBRARY].clear();
    }
    select_tab(LIBRARY);
}

extern "C" fn on_logout(_: Id, _: Sel, _: Id) {
    api::logout();
    {
        let mut s = st();
        s.stacks[HOME].clear();
        s.stacks[LIBRARY].clear();
        s.liked.clear();
    }
    select_tab(HOME);
}

extern "C" fn on_like(_: Id, _: Sel, _: Id) {
    if !api::logged_in() {
        st().status = tr("Войдите в аккаунт, чтобы ставить лайки", "Sign in to like tracks").into();
        refresh_ui();
        return;
    }
    let (id, on) = {
        let mut s = st();
        let Some(id) = s.current().map(|t| t.id.clone()) else { return };
        let on = !s.liked.contains(&id);
        if on { s.liked.insert(id.clone()) } else { s.liked.remove(&id) };
        (id, on)
    };
    refresh_ui();
    std::thread::spawn(move || {
        if !api::like(&id, on) {
            let mut s = st();
            if on { s.liked.remove(&id) } else { s.liked.insert(id) };
            s.status = tr("Не удалось изменить лайк", "Could not change the like").into();
            drop(s);
            poke();
        }
    });
}

extern "C" fn on_shuffle(_: Id, _: Sel, _: Id) {
    toggle_shuffle();
}

extern "C" fn on_repeat(_: Id, _: Sel, _: Id) {
    let repeat = {
        let mut s = st();
        s.repeat = (s.repeat + 1) % 3;
        s.status = [tr("Повтор выключен", "Repeat off"), tr("Повтор очереди", "Repeat queue"), tr("Повтор трека", "Repeat track")][s.repeat as usize].into();
        s.repeat
    };
    save_pref("repeat", repeat as f64);
    refresh_ui();
}

/// Переключить качество звука по кругу: 128 → 256 (Premium, после входа) → 48 кбит/с.
/// Действует со следующего трека.
extern "C" fn on_quality(_: Id, _: Sel, _: Id) {
    let quality = match api::QUALITY.load(Relaxed) {
        0 if api::logged_in() => api::QUALITY_HIGH,
        0 | api::QUALITY_HIGH => api::QUALITY_LOW,
        _ => 0,
    };
    api::QUALITY.store(quality, Relaxed);
    save_pref("quality", quality as f64);
    {
        let mut s = st();
        // Уже скачанное во временную папку было в прежнем качестве.
        s.files.clear();
        s.status = match quality {
            api::QUALITY_HIGH => tr(
                "Качество: высокое, 256 кбит/с (нужен Premium) — со следующего трека",
                "Quality: high, 256 kbps (needs Premium) — from the next track",
            ),
            api::QUALITY_LOW => tr("Качество: экономное, 48 кбит/с — со следующего трека", "Quality: data saver, 48 kbps — from the next track"),
            _ => tr("Качество: обычное, 128 кбит/с — со следующего трека", "Quality: normal, 128 kbps — from the next track"),
        }
        .into();
    }
    api::clear_cache();
    refresh_ui();
}

/// Переключить язык интерфейса (применяется при следующем запуске).
extern "C" fn on_language(_: Id, _: Sel, _: Id) {
    let defaults = msg![Id; cls(c"NSUserDefaults"), c"standardUserDefaults"];
    msg![(); defaults, c"setObject:forKey:", ns(if is_ru() { "en" } else { "ru" }) => Id, ns("lang") => Id];
    st().status = tr("Перезапустите приложение — язык сменится", "Restart the app to switch the language").into();
    refresh_ui();
}

/// Клик мимо открытой панели эквалайзера закрывает её (клик по её кнопке — дело самой кнопки).
fn close_eq_on_click_outside(event: Id) {
    let Some(u) = UI.get() else { return };
    if msg![bool; u.eq_panel, c"isHidden"] {
        return;
    }
    let at = msg![Point; event, c"locationInWindow"];
    let inside = |view: Id| {
        let r = msg![Rect; view, c"convertRect:toView:", msg![Rect; view, c"bounds"] => Rect, null_mut() => Id];
        at.x >= r.x && at.x <= r.x + r.w && at.y >= r.y && at.y <= r.y + r.h
    };
    if !inside(u.eq_panel) && !inside(u.eq_btn) {
        msg![(); u.eq_panel, c"setHidden:", true => bool];
    }
}

extern "C" fn on_eq_toggle(_: Id, _: Sel, _: Id) {
    let panel = ui().eq_panel;
    msg![(); panel, c"setHidden:", !msg![bool; panel, c"isHidden"] => bool];
}

/// Движок одной полосы эквалайзера (номер полосы — в tag).
extern "C" fn on_eq(_: Id, _: Sel, sender: Id) {
    let band = msg![isize; sender, c"tag"] as usize;
    let db = msg![f64; sender, c"doubleValue"];
    eq::set_gain(band, db);
    save_pref(&format!("eq{band}"), db);
    tint(ui().eq_btn, !eq::is_flat());
}

extern "C" fn on_eq_preset(_: Id, _: Sel, sender: Id) {
    let index = msg![isize; sender, c"indexOfSelectedItem"];
    let Some((_, _, gains)) = eq::PRESETS.get(index as usize) else { return };
    for (band, &db) in gains.iter().enumerate() {
        eq::set_gain(band, db);
        save_pref(&format!("eq{band}"), db);
        msg![(); ui().eq_sliders[band], c"setDoubleValue:", db => f64];
    }
    tint(ui().eq_btn, !eq::is_flat());
}

extern "C" fn on_play_pause(_: Id, _: Sel, _: Id) {
    toggle();
}
extern "C" fn on_next(_: Id, _: Sel, _: Id) {
    advance(false);
}
extern "C" fn on_prev(_: Id, _: Sel, _: Id) {
    previous();
}

extern "C" fn on_seek(_: Id, _: Sel, sender: Id) {
    seek_to(msg![f64; sender, c"doubleValue"]);
}

extern "C" fn on_volume(_: Id, _: Sel, sender: Id) {
    let v = msg![f64; sender, c"doubleValue"];
    for p in ui().players {
        msg![(); p, c"setVolume:", v as f32 => f32];
    }
    st().volume = v;
    save_pref("volume", v);
}

/// Дважды в секунду: позиция, конец трека, ошибки.
extern "C" fn on_tick(_: Id, _: Sel, _: Id) {
    let u = ui();
    let p = player();
    let item = msg![Id; p, c"currentItem"];
    if item.is_null() {
        return;
    }
    let cur = msg![CMTime; p, c"currentTime"].secs();
    if msg![isize; item, c"status"] == 2 {
        let err = from_ns(msg![Id; msg![Id; item, c"error"], c"localizedDescription"]);
        if debug() {
            eprintln!("player error: {err}");
        }
        {
            let mut s = st();
            let id = s.queue.get(s.pos).map(|t| t.id.clone());
            match (s.interim.take(), id) {
                // Быстрая ссылка не сработала — молча ждём полный поток.
                (Some(interim), _) => {
                    s.handover = None;
        s.switch_at = None;
                    if s.file(&interim).is_some() || s.resolving.contains(&interim) {
                        s.start_at = Some(cur);
                        s.want = Some(interim);
                        s.status = tr("Загрузка трека…", "Loading track…").into();
                    } else {
                        s.playing = false;
                        s.status = format!("{}: {err}", tr("Ошибка воспроизведения", "Playback error"));
                    }
                }
                (None, id) => {
                    if let Some(id) = id {
                        s.files.remove(&id);
                    }
                    s.playing = false;
                    s.status = format!("{}: {err}", tr("Ошибка воспроизведения", "Playback error"));
                }
            }
        }
        stop_handover_timer();
        clear_player(p);
        clear_player(standby());
        refresh_ui();
        return;
    }
    let (known, playing) = {
        let s = st();
        (s.queue.get(s.pos).map_or(0, |t| t.dur) as f64, s.playing)
    };
    // Длительность из метаданных надёжнее той, что сообщает плеер.
    let dur = if known > 0.0 { known } else { msg![CMTime; item, c"duration"].secs() };
    if dur > 0.0 {
        msg![(); u.seek, c"setMaxValue:", dur => f64];
        set_text(u.t_dur, &fmt_time(dur));
    }
    msg![(); u.seek, c"setDoubleValue:", cur => f64];
    set_text(u.t_cur, &fmt_time(cur));
    if debug() {
        let (interim, want) = {
            let s = st();
            (s.interim.is_some(), s.want.is_some())
        };
        eprintln!(
            "tick cur={cur:.1} rate={} control={} player={} interim={interim} want={want}",
            msg![f32; p, c"rate"], msg![isize; p, c"timeControlStatus"], ACTIVE.load(Relaxed)
        );
    }
    if playing && known > 0.0 && cur >= known - 0.4 {
        advance(true);
    }
}

extern "C" fn on_ended(_: Id, _: Sel, note: Id) {
    // Быстрая ссылка заканчивается раньше трека — это не конец песни.
    if st().interim.is_some() {
        return;
    }
    if msg![Id; note, c"object"] == msg![Id; player(), c"currentItem"] {
        advance(true);
    }
}

// Медиаклавиши и виджет «Исполняется» (MPRemoteCommandCenter). 0 = успех.
extern "C" fn remote_toggle(_: Id, _: Sel, _: Id) -> isize {
    toggle();
    0
}
extern "C" fn remote_play(_: Id, _: Sel, _: Id) -> isize {
    if !st().playing {
        toggle();
    }
    0
}
extern "C" fn remote_pause(_: Id, _: Sel, _: Id) -> isize {
    if st().playing {
        toggle();
    }
    0
}
extern "C" fn remote_next(_: Id, _: Sel, _: Id) -> isize {
    advance(false);
    0
}
extern "C" fn remote_prev(_: Id, _: Sel, _: Id) -> isize {
    previous();
    0
}

fn submenu(main_menu: Id, title: &str, items: &[(&str, &CStr, &str)]) {
    let holder = msg![Id; cls(c"NSMenuItem"), c"new"];
    msg![(); main_menu, c"addItem:", holder => Id];
    let menu = msg![Id; msg![Id; cls(c"NSMenu"), c"alloc"], c"initWithTitle:", ns(title) => Id];
    msg![(); holder, c"setSubmenu:", menu => Id];
    for &(name, action, key) in items {
        // Через «|» — запасное сочетание: оно работает, но в меню не показывается.
        for (n, key) in key.split('|').enumerate() {
            // Пробел — без ⌘; стрелки — служебные символы AppKit.
            let (key, bare) = match key {
                "space" => (" ", true),
                "right" => ("\u{f703}", false),
                "left" => ("\u{f702}", false),
                k => (k, false),
            };
            let item = msg![Id; msg![Id; cls(c"NSMenuItem"), c"alloc"], c"initWithTitle:action:keyEquivalent:",
                ns(name) => Id, sel(action) => Sel, ns(key) => Id];
            if bare {
                msg![(); item, c"setKeyEquivalentModifierMask:", 0 => usize];
            }
            if matches!(key, " " | "\u{f703}" | "\u{f702}") {
                msg![(); item, c"setTag:", TYPING_KEY => isize];
            }
            if n > 0 {
                msg![(); item, c"setHidden:", true => bool];
                msg![(); item, c"setAllowsKeyEquivalentWhenHidden:", true => bool];
            }
            msg![(); menu, c"addItem:", item => Id];
        }
    }
}

/// Пробел — пауза. До окна клавиша доходит, только если её никто не обработал,
/// так что в поле поиска пробел остаётся пробелом. Остальное — как у обычного окна.
extern "C" fn window_key_down(this: Id, cmd: Sel, event: Id) {
    const MODIFIERS: usize = (1 << 18) | (1 << 19) | (1 << 20); // ⌃ ⌥ ⌘
    let plain = msg![usize; event, c"modifierFlags"] & MODIFIERS == 0;
    if plain && from_ns(msg![Id; event, c"charactersIgnoringModifiers"]) == " " {
        if !msg![bool; event, c"isARepeat"] {
            toggle();
        }
        return;
    }
    // Esc закрывает то, что открыто поверх списка: эквалайзер, затем страницу трека.
    const ESCAPE: u16 = 53;
    if plain && msg![u16; event, c"keyCode"] == ESCAPE {
        let panel = ui().eq_panel;
        if !msg![bool; panel, c"isHidden"] {
            msg![(); panel, c"setHidden:", true => bool];
            return;
        }
        if NP_OPEN.load(Relaxed) {
            show_now_playing(false);
            return;
        }
    }
    let default: extern "C" fn(Id, Sel, Id) =
        unsafe { std::mem::transmute(class_getMethodImplementation(cls(c"NSWindow"), cmd)) };
    default(this, cmd, event);
}

/// Свайп двумя пальцами по трекпаду: накопленный сдвиг и что про жест уже решено.
#[derive(Default)]
struct Swipe {
    dx: f64,
    dy: f64,
    in_zone: bool,           // жест начат над страницей трека или нижней панелью
    horizontal: Option<bool>, // None — направление ещё не ясно
    fired: bool,
}
static SWIPE: Mutex<Swipe> = Mutex::new(Swipe { dx: 0.0, dy: 0.0, in_zone: false, horizontal: None, fired: false });

/// Горизонтальный свайп двумя пальцами по странице трека или нижней панели листает треки:
/// влево — следующий, вправо — предыдущий. Возвращает true, если событие забрано
/// (иначе тот же жест заодно двигал бы ползунки под курсором).
fn track_swipe(event: Id) -> bool {
    let Some(u) = UI.get() else { return false };
    let (phase, momentum) = (msg![usize; event, c"phase"], msg![usize; event, c"momentumPhase"]);
    let mut swipe = SWIPE.lock().unwrap();
    if momentum != 0 {
        return swipe.horizontal == Some(true); // инерция после нашего свайпа
    }
    match phase {
        1 | 32 => {
            let at = msg![Point; event, c"locationInWindow"];
            let page = msg![Rect; u.np, c"frame"];
            let over_page = NP_OPEN.load(Relaxed) && at.y >= page.y && at.y <= page.y + page.h;
            *swipe = Swipe { in_zone: at.y < 146.0 || over_page, ..Default::default() };
            false
        }
        4 if swipe.in_zone => {
            swipe.dx += msg![f64; event, c"scrollingDeltaX"];
            swipe.dy += msg![f64; event, c"scrollingDeltaY"];
            if swipe.horizontal.is_none() && swipe.dx.abs() + swipe.dy.abs() > 8.0 {
                swipe.horizontal = Some(swipe.dx.abs() > swipe.dy.abs() * 1.5);
            }
            if swipe.horizontal != Some(true) {
                return false;
            }
            if !swipe.fired && swipe.dx.abs() > 50.0 {
                swipe.fired = true;
                // При «естественной» прокрутке сдвиг совпадает с движением пальцев.
                let natural = msg![bool; event, c"isDirectionInvertedFromDevice"];
                let fingers_left = (swipe.dx < 0.0) == natural;
                drop(swipe);
                if st().started {
                    if fingers_left { advance(false) } else { step_back() }
                }
            }
            true
        }
        8 | 16 => swipe.horizontal == Some(true),
        _ => false,
    }
}

extern "C" fn window_send_event(this: Id, cmd: Sel, event: Id) {
    const LEFT_MOUSE_DOWN: usize = 1;
    const SCROLL_WHEEL: usize = 22;
    let kind = msg![usize; event, c"type"];
    if kind == SCROLL_WHEEL && track_swipe(event) {
        return;
    }
    if kind == LEFT_MOUSE_DOWN {
        close_eq_on_click_outside(event);
    }
    let default: extern "C" fn(Id, Sel, Id) =
        unsafe { std::mem::transmute(class_getMethodImplementation(cls(c"NSWindow"), cmd)) };
    default(this, cmd, event);
}

/// Метка пунктов меню, чьи клавиши нужны и при наборе текста (пробел, ⌘→, ⌘←).
const TYPING_KEY: isize = 1;

/// Такие пункты выключены, пока идёт ввод текста (поиск) или открыто другое окно (вход в аккаунт):
/// выключенный пункт клавишу не перехватывает, и она доходит до поля ввода.
extern "C" fn validate_menu_item(_: Id, _: Sel, item: Id) -> bool {
    if msg![isize; item, c"tag"] != TYPING_KEY {
        return true;
    }
    let Some(ui) = UI.get() else { return false };
    let key_window = msg![Id; msg![Id; cls(c"NSApplication"), c"sharedApplication"], c"keyWindow"];
    if key_window != ui.window {
        return false;
    }
    let responder = msg![Id; ui.window, c"firstResponder"];
    !msg![bool; responder, c"isKindOfClass:", cls(c"NSText") => Id]
}

/// Маски автоподгонки: 1 — плавающий левый край, 2 — тянется по ширине, 8 — плавающий низ, 16 — по высоте.
fn place(parent: Id, view: Id, frame: Rect, mask: usize) -> Id {
    msg![(); view, c"setFrame:", frame => Rect];
    msg![(); view, c"setAutoresizingMask:", mask => usize];
    msg![(); parent, c"addSubview:", view => Id];
    view
}

/// Плавающая панель Liquid Glass (macOS 26+); на старых системах — обычное размытие.
/// Возвращает саму панель и вид, в который кладётся содержимое.
fn glass_panel(parent: Id, frame: Rect, mask: usize, radius: f64) -> (Id, Id) {
    let content = msg![Id; cls(c"NSView"), c"new"];
    // Размер задаём до добавления содержимого, иначе автоподгонка растянет его от нуля.
    msg![(); content, c"setFrame:", Rect { x: 0.0, y: 0.0, w: frame.w, h: frame.h } => Rect];
    let glass = cls(c"NSGlassEffectView");
    let panel = if !glass.is_null() {
        let panel = msg![Id; glass, c"new"];
        msg![(); panel, c"setFrame:", frame => Rect];
        msg![(); panel, c"setCornerRadius:", radius => f64];
        msg![(); panel, c"setContentView:", content => Id];
        panel
    } else {
        let panel = msg![Id; cls(c"NSVisualEffectView"), c"new"];
        msg![(); panel, c"setFrame:", frame => Rect];
        msg![(); panel, c"setMaterial:", 6 => isize];
        msg![(); panel, c"setBlendingMode:", 1 => isize];
        msg![(); panel, c"setState:", 1 => isize];
        msg![(); panel, c"setWantsLayer:", true => bool];
        let layer = msg![Id; panel, c"layer"];
        msg![(); layer, c"setCornerRadius:", radius => f64];
        msg![(); layer, c"setMasksToBounds:", true => bool];
        msg![(); content, c"setAutoresizingMask:", 2 | 16 => usize];
        msg![(); panel, c"addSubview:", content => Id];
        panel
    };
    place(parent, panel, frame, mask);
    (panel, content)
}

fn label(parent: Id, frame: Rect, mask: usize, font: Id, color: &CStr) -> Id {
    let l = msg![Id; cls(c"NSTextField"), c"labelWithString:", ns("") => Id];
    msg![(); l, c"setFont:", font => Id];
    msg![(); l, c"setLineBreakMode:", 4 => usize]; // обрезать хвост многоточием
    msg![(); l, c"setTextColor:", msg![Id; cls(c"NSColor"), color] => Id];
    place(parent, l, frame, mask)
}

/// Подпись автора. RusTube — от Rust, а не от «рус»: автор из Украины.
const SIGNATURE: &str = "aufkm — are you fucking kidding me?\n\
RusTube = Rust + Tube. \"Rus\" is for Rust, not for Russia. Made in Ukraine. Слава Україні! 🇺🇦";

fn main() {
    // rustube-music --aufkm
    if std::env::args().any(|a| a == "--aufkm") {
        println!("{SIGNATURE}");
        return;
    }
    unsafe { objc_autoreleasePoolPush() };
    disable_http_cache();
    api::clear_cache();
    std::thread::spawn(|| offline::sweep(true)); // убрать недокачанное с прошлого раза
    api::load_session();
    let app = msg![Id; cls(c"NSApplication"), c"sharedApplication"];
    msg![bool; app, c"setActivationPolicy:", 0 => isize];

    // Один объект-делегат на всё: приложение, таблица, кнопки, таймеры, медиаклавиши, окно входа.
    let class = unsafe { objc_allocateClassPair(cls(c"NSObject"), c"RTMDelegate".as_ptr(), 0) };
    let add = |name: &CStr, imp: *const c_void, types: &CStr| add_method(class, name, imp, types);
    let (v, q) = (c"v@:@", c"q@:@");
    add(c"applicationShouldTerminateAfterLastWindowClosed:", quit_after_last_window as *const c_void, c"B@:@");
    add(c"validateMenuItem:", validate_menu_item as *const c_void, c"B@:@");
    add(c"numberOfRowsInTableView:", row_count as *const c_void, q);
    add(c"tableView:objectValueForTableColumn:row:", row_value as *const c_void, c"@@:@@q");
    add(c"tableView:heightOfRow:", row_height as *const c_void, c"d@:@q");
    add(c"tableView:shouldSelectRow:", row_selectable as *const c_void, c"B@:@q");
    add(c"refresh:", on_refresh as *const c_void, v);
    add(c"redraw:", on_redraw as *const c_void, v);
    add(c"onSearch:", on_search as *const c_void, v);
    add(c"onFocusSearch:", on_focus_search as *const c_void, v);
    add(c"onTab:", on_tab as *const c_void, v);
    add(c"onBack:", on_back as *const c_void, v);
    add(c"onRow:", on_row as *const c_void, v);
    add(c"onNowPlaying:", on_now_playing as *const c_void, v);
    add(c"onSaveRow:", on_save_row as *const c_void, v);
    add(c"onSaveCurrent:", on_save_current as *const c_void, v);
    add(c"onSavePage:", on_save_page as *const c_void, v);
    add(c"onPlayNext:", on_play_next as *const c_void, v);
    add(c"onLogin:", on_login as *const c_void, v);
    add(c"onLogout:", on_logout as *const c_void, v);
    add(c"onLike:", on_like as *const c_void, v);
    add(c"onShuffle:", on_shuffle as *const c_void, v);
    add(c"onRepeat:", on_repeat as *const c_void, v);
    add(c"onEqToggle:", on_eq_toggle as *const c_void, v);
    add(c"onLanguage:", on_language as *const c_void, v);
    add(c"onQuality:", on_quality as *const c_void, v);
    add(c"onLyrics:", on_lyrics as *const c_void, v);
    add(c"onLyricsTick:", on_lyrics_tick as *const c_void, v);
    add(c"onLyricsScroll:", on_lyrics_scroll as *const c_void, v);
    add(c"textView:clickedOnLink:atIndex:", on_lyric_click as *const c_void, c"B@:@@Q");
    add(c"onEq:", on_eq as *const c_void, v);
    add(c"onEqPreset:", on_eq_preset as *const c_void, v);
    add(c"onPlayPause:", on_play_pause as *const c_void, v);
    add(c"onNext:", on_next as *const c_void, v);
    add(c"onPrev:", on_prev as *const c_void, v);
    add(c"onSeek:", on_seek as *const c_void, v);
    add(c"onVolume:", on_volume as *const c_void, v);
    add(c"onTick:", on_tick as *const c_void, v);
    add(c"onHandover:", on_handover as *const c_void, v);
    add(c"onEnded:", on_ended as *const c_void, v);
    add(c"remoteToggle:", remote_toggle as *const c_void, q);
    add(c"remotePlay:", remote_play as *const c_void, q);
    add(c"remotePause:", remote_pause as *const c_void, q);
    add(c"remoteNext:", remote_next as *const c_void, q);
    add(c"remotePrev:", remote_prev as *const c_void, q);
    add(c"webView:didFinishNavigation:", login::nav_finished as *const c_void, c"v@:@@");
    add(c"windowWillClose:", login::will_close as *const c_void, v);
    add(c"loginCleanup:", login::cleanup as *const c_void, v);
    add(c"loginDone:", on_login_done as *const c_void, v);
    unsafe { objc_registerClassPair(class) };
    let delegate = msg![Id; class, c"new"];
    msg![(); app, c"setDelegate:", delegate => Id];

    let menu = msg![Id; cls(c"NSMenu"), c"new"];
    submenu(menu, APP, &[
        (tr("Войти в аккаунт…", "Sign in…"), c"onLogin:", ""),
        (tr("Выйти из аккаунта", "Sign out"), c"onLogout:", ""),
        (tr("Качество звука: 128 → 256 → 48 кбит/с", "Audio quality: 128 → 256 → 48 kbps"), c"onQuality:", ""),
        (tr("Switch to English", "Переключить на русский"), c"onLanguage:", ""),
        (tr("Скрыть", "Hide"), c"hide:", "h"),
        (tr("Завершить", "Quit"), c"terminate:", "q"),
    ]);
    submenu(menu, tr("Правка", "Edit"), &[
        (tr("Отменить", "Undo"), c"undo:", "z"),
        (tr("Вырезать", "Cut"), c"cut:", "x"),
        (tr("Копировать", "Copy"), c"copy:", "c"),
        (tr("Вставить", "Paste"), c"paste:", "v"),
        (tr("Выбрать всё", "Select All"), c"selectAll:", "a"),
    ]);
    submenu(menu, tr("Управление", "Controls"), &[
        (tr("Пауза / Играть", "Play / Pause"), c"onPlayPause:", "space|p"),
        (tr("Следующий", "Next"), c"onNext:", "right|n"),
        (tr("Предыдущий", "Previous"), c"onPrev:", "left|b"),
        (tr("Перемешать", "Shuffle"), c"onShuffle:", "s"),
        (tr("Повтор", "Repeat"), c"onRepeat:", "r"),
        (tr("Эквалайзер", "Equalizer"), c"onEqToggle:", "e"),
        (tr("Нравится", "Like"), c"onLike:", "l"),
        (tr("Страница трека", "Now playing"), c"onNowPlaying:", "i"),
        (tr("Скачать трек для офлайна", "Download track for offline"), c"onSaveCurrent:", "d"),
        (tr("Текст песни", "Lyrics"), c"onLyrics:", "t"),
        (tr("Скачать плейлист для офлайна", "Download playlist for offline"), c"onSavePage:", "D"),
        (tr("Назад", "Back"), c"onBack:", "["),
        (tr("Поиск", "Search"), c"onFocusSearch:", "f"),
    ]);
    submenu(menu, tr("Окно", "Window"), &[
        (tr("Свернуть", "Minimize"), c"performMiniaturize:", "m"),
        (tr("Закрыть", "Close"), c"performClose:", "w"),
    ]);
    msg![(); app, c"setMainMenu:", menu => Id];

    // Окно: содержимое на всю высоту, под ним — системное размытие того, что позади окна.
    let frame = Rect { x: 0.0, y: 0.0, w: 420.0, h: 680.0 };
    let window_class = unsafe { objc_allocateClassPair(cls(c"NSWindow"), c"RTMWindow".as_ptr(), 0) };
    add_method(window_class, c"keyDown:", window_key_down as *const c_void, c"v@:@");
    add_method(window_class, c"sendEvent:", window_send_event as *const c_void, c"v@:@");
    unsafe { objc_registerClassPair(window_class) };
    let window = msg![Id; msg![Id; window_class, c"alloc"], c"initWithContentRect:styleMask:backing:defer:",
        frame => Rect, 15 | (1 << 15) => usize, 2 => usize, false => bool];
    msg![(); window, c"setTitle:", ns(APP) => Id];
    msg![(); window, c"setTitlebarAppearsTransparent:", true => bool];
    msg![(); window, c"setTitleVisibility:", 1 => isize];
    msg![(); window, c"setMovableByWindowBackground:", true => bool];
    let dark = msg![Id; cls(c"NSAppearance"), c"appearanceNamed:", ns("NSAppearanceNameVibrantDark") => Id];
    msg![(); window, c"setAppearance:", dark => Id];
    msg![(); window, c"setContentMinSize:", Size { w: 400.0, h: 420.0 } => Size];
    let glass = msg![Id; cls(c"NSVisualEffectView"), c"new"];
    msg![(); glass, c"setMaterial:", 13 => isize]; // HUD — самый прозрачный из системных
    msg![(); glass, c"setBlendingMode:", 0 => isize]; // размывать то, что за окном
    msg![(); glass, c"setState:", 1 => isize]; // и когда окно неактивно
    msg![(); window, c"setContentView:", glass => Id];
    msg![(); window, c"center"];
    msg![bool; window, c"setFrameAutosaveName:", ns("player2") => Id];
    let root = glass;
    // Сохранённый размер окна мог отличаться — раскладываем от фактического.
    let b = msg![Rect; root, c"bounds"];
    let (w, h) = (b.w, b.h);

    // Список занимает всё окно, а панели управления из стекла плавают поверх него:
    // строки прокручиваются под ними и преломляются.
    let backdrop = msg![Id; cls(c"NSView"), c"new"];
    place(root, backdrop, Rect { x: 0.0, y: 0.0, w, h }, 2 | 16);
    msg![(); backdrop, c"setWantsLayer:", true => bool];
    msg![(); backdrop, c"setAlphaValue:", 0.6 => f64];
    let clear = msg![Id; cls(c"NSColor"), c"clearColor"];
    let scroll = msg![Id; cls(c"NSScrollView"), c"new"];
    place(root, scroll, Rect { x: 0.0, y: 0.0, w, h }, 2 | 16);
    msg![(); scroll, c"setHasVerticalScroller:", true => bool];
    msg![(); scroll, c"setDrawsBackground:", false => bool];
    msg![(); scroll, c"setAutomaticallyAdjustsContentInsets:", false => bool];
    msg![(); scroll, c"setContentInsets:", EdgeInsets { top: 114.0, left: 0.0, bottom: 150.0, right: 0.0 } => EdgeInsets];
    let table = msg![Id; cls(c"NSTableView"), c"new"];
    let new_column = |name: &str, width: f64, resizable: bool| {
        let c = msg![Id; msg![Id; cls(c"NSTableColumn"), c"alloc"], c"initWithIdentifier:", ns(name) => Id];
        msg![(); c, c"setEditable:", false => bool];
        msg![(); c, c"setWidth:", width => f64];
        msg![(); c, c"setResizingMask:", resizable as usize => usize];
        msg![(); table, c"addTableColumn:", c => Id];
        c
    };
    let art_column = new_column("art", 38.0, false);
    msg![(); art_column, c"setMinWidth:", 38.0 => f64];
    msg![(); art_column, c"setMaxWidth:", 38.0 => f64];
    let image_cell = msg![Id; cls(c"NSImageCell"), c"new"];
    msg![(); art_column, c"setDataCell:", image_cell => Id];
    let text_column = new_column("track", w - 100.0, true);
    msg![(); msg![Id; text_column, c"dataCell"], c"setWraps:", true => bool];
    msg![(); table, c"setHeaderView:", null_mut() => Id];
    msg![(); table, c"setBackgroundColor:", clear => Id];
    msg![(); table, c"setStyle:", 2 => isize]; // скруглённое выделение с отступами
    msg![(); table, c"setIntercellSpacing:", Size { w: 8.0, h: 6.0 } => Size];
    msg![(); table, c"setColumnAutoresizingStyle:", 4 => usize]; // тянется только последняя колонка
    msg![(); table, c"setDataSource:", delegate => Id];
    msg![(); table, c"setDelegate:", delegate => Id];
    msg![(); table, c"setTarget:", delegate => Id];
    msg![(); table, c"setDoubleAction:", sel(c"onRow:") => Sel];
    // Меню по правому клику на строке.
    let row_menu = msg![Id; cls(c"NSMenu"), c"new"];
    for (name, action) in [
        (tr("Играть", "Play"), c"onRow:"),
        (tr("Играть следующим", "Play next"), c"onPlayNext:"),
        (tr("Скачать для офлайна", "Download for offline"), c"onSaveRow:"),
    ] {
        let item = msg![Id; msg![Id; cls(c"NSMenuItem"), c"alloc"], c"initWithTitle:action:keyEquivalent:",
            ns(name) => Id, sel(action) => Sel, ns("") => Id];
        msg![(); item, c"setTarget:", delegate => Id];
        msg![(); row_menu, c"addItem:", item => Id];
    }
    msg![(); table, c"setMenu:", row_menu => Id];
    msg![(); scroll, c"setDocumentView:", table => Id];
    msg![(); table, c"sizeLastColumnToFit"];

    let button = |parent: Id, icon: &str, action: &CStr, frame: Rect, mask: usize| {
        let b = msg![Id; cls(c"NSButton"), c"buttonWithImage:target:action:",
            symbol(icon) => Id, delegate => Id, sel(action) => Sel];
        msg![(); b, c"setBordered:", false => bool];
        place(parent, b, frame, mask)
    };
    let pw = w - 16.0; // ширина панелей

    // Большая страница трека: занимает место списка между панелями.
    let np = msg![Id; cls(c"NSView"), c"new"];
    let np_h = h - 114.0 - 150.0;
    place(root, np, Rect { x: 0.0, y: 150.0, w, h: np_h }, 2 | 16);
    msg![(); np, c"setHidden:", true => bool];
    // Всё держится по центру и у верхнего края: поля слева, справа и снизу — плавающие.
    let centered = 1 | 4 | 8;
    let art = (np_h - 150.0).clamp(160.0, 300.0);
    let np_cover = msg![Id; cls(c"NSImageView"), c"new"];
    place(np, np_cover, Rect { x: (w - art) / 2.0, y: np_h - art - 16.0, w: art, h: art }, centered);
    msg![(); np_cover, c"setImageScaling:", 3 => usize];
    msg![(); np_cover, c"setWantsLayer:", true => bool];
    let big_layer = msg![Id; np_cover, c"layer"];
    msg![(); big_layer, c"setCornerRadius:", 14.0 => f64];
    msg![(); big_layer, c"setMasksToBounds:", true => bool];
    let big_font = msg![Id; cls(c"NSFont"), c"boldSystemFontOfSize:", 20.0 => f64];
    let mid_font = msg![Id; cls(c"NSFont"), c"systemFontOfSize:", 14.0 => f64];
    let note_font = msg![Id; cls(c"NSFont"), c"systemFontOfSize:", 11.0 => f64];
    let line = |y: f64, height: f64, font: Id, color: &CStr| {
        let l = label(np, Rect { x: 20.0, y, w: w - 40.0, h: height }, 2 | 8, font, color);
        msg![(); l, c"setAlignment:", ALIGN_CENTER => usize];
        l
    };
    let text_top = np_h - art - 16.0;
    let np_title = line(text_top - 38.0, 26.0, big_font, c"labelColor");
    let np_artist = line(text_top - 60.0, 20.0, mid_font, c"secondaryLabelColor");
    let np_next = line(text_top - 112.0, 16.0, note_font, c"tertiaryLabelColor");
    let np_button = |icon: &str, action: &CStr, dx: f64| {
        let b = msg![Id; cls(c"NSButton"), c"buttonWithImage:target:action:",
            symbol(icon) => Id, delegate => Id, sel(action) => Sel];
        msg![(); b, c"setBordered:", false => bool];
        place(np, b, Rect { x: w / 2.0 + dx, y: text_top - 94.0, w: 36.0, h: 30.0 }, centered)
    };
    let np_save = np_button("arrow.down.circle", c"onSaveCurrent:", -62.0);
    let np_like = np_button("heart", c"onLike:", -18.0);
    let np_lyrics_btn = np_button("quote.bubble", c"onLyrics:", 26.0);
    // Текст песни показывается на месте обложки.
    let np_lyrics = msg![Id; cls(c"NSTextView"), c"scrollableTextView"];
    place(np, np_lyrics, Rect { x: 40.0, y: text_top, w: w - 80.0, h: art + 8.0 }, 2 | 8);
    msg![(); np_lyrics, c"setDrawsBackground:", false => bool];
    msg![(); np_lyrics, c"setBorderType:", 0 => usize];
    msg![(); np_lyrics, c"setAutohidesScrollers:", true => bool];
    msg![(); np_lyrics, c"setHidden:", true => bool];
    let np_text = msg![Id; np_lyrics, c"documentView"];
    msg![(); np_text, c"setDrawsBackground:", false => bool];
    msg![(); np_text, c"setEditable:", false => bool];
    msg![(); np_text, c"setFont:", msg![Id; cls(c"NSFont"), c"systemFontOfSize:", 15.0 => f64] => Id];
    msg![(); np_text, c"setTextColor:", msg![Id; cls(c"NSColor"), c"labelColor"] => Id];
    msg![(); np_text, c"setAlignment:", ALIGN_CENTER => usize];
    // Строки текста с таймингами — ссылки (клик перематывает), но выглядят как обычный текст.
    msg![(); np_text, c"setLinkTextAttributes:", msg![Id; cls(c"NSDictionary"), c"dictionary"] => Id];
    msg![(); np_text, c"setDelegate:", delegate => Id];

    // Верхняя панель (под прозрачным заголовком окна): вкладки, «назад», поиск.
    let (_, top) = glass_panel(root, Rect { x: 8.0, y: h - 108.0, w: pw, h: 76.0 }, 2 | 8, 18.0);
    // Вкладки — значками; название видно во всплывающей подсказке и читается VoiceOver.
    let names = [
        ("house.fill", tr("Главная", "Home")),
        ("magnifyingglass", tr("Поиск", "Search")),
        ("music.note.list", tr("Медиатека", "Library")),
        ("list.bullet", tr("Очередь", "Queue")),
    ];
    let icons = names.map(|(icon, name)| {
        let image = symbol(icon);
        msg![(); image, c"setAccessibilityDescription:", ns(name) => Id];
        image
    });
    let images = msg![Id; cls(c"NSArray"), c"arrayWithObjects:count:", icons.as_ptr() => *const Id, icons.len() => usize];
    let tabs = msg![Id; cls(c"NSSegmentedControl"), c"segmentedControlWithImages:trackingMode:target:action:",
        images => Id, 0 => usize, delegate => Id, sel(c"onTab:") => Sel];
    for (i, (_, name)) in names.iter().enumerate() {
        msg![(); tabs, c"setToolTip:forSegment:", ns(name) => Id, i as isize => isize];
    }
    place(top, tabs, Rect { x: 10.0, y: 42.0, w: pw - 20.0, h: 24.0 }, 2);
    let back = button(top, "chevron.left", c"onBack:", Rect { x: 6.0, y: 8.0, w: 28.0, h: 28.0 }, 0);
    let search = msg![Id; cls(c"NSSearchField"), c"new"];
    place(top, search, Rect { x: 38.0, y: 8.0, w: pw - 48.0, h: 28.0 }, 2);
    msg![(); search, c"setPlaceholderString:", ns(tr("Трек, исполнитель, альбом…", "Song, artist, album…")) => Id];
    msg![(); msg![Id; search, c"cell"], c"setSendsWholeSearchString:", true => bool];
    msg![(); search, c"setTarget:", delegate => Id];
    msg![(); search, c"setAction:", sel(c"onSearch:") => Sel];

    // Нижняя панель: обложка, что играет, лайк, перемотка, кнопки, громкость.
    let (_, bar) = glass_panel(root, Rect { x: 8.0, y: 8.0, w: pw, h: 134.0 }, 2, 22.0);
    let bold = msg![Id; cls(c"NSFont"), c"boldSystemFontOfSize:", 14.0 => f64];
    let small = msg![Id; cls(c"NSFont"), c"systemFontOfSize:", 12.0 => f64];
    let tiny = msg![Id; cls(c"NSFont"), c"systemFontOfSize:", 10.0 => f64];
    let digits = msg![Id; cls(c"NSFont"), c"monospacedDigitSystemFontOfSize:weight:", 11.0 => f64, 0.0 => f64];

    let cover = msg![Id; cls(c"NSImageView"), c"new"];
    place(bar, cover, Rect { x: 10.0, y: 68.0, w: 56.0, h: 56.0 }, 0);
    msg![(); cover, c"setImageScaling:", 3 => usize]; // вписать пропорционально
    msg![(); cover, c"setWantsLayer:", true => bool];
    let layer = msg![Id; cover, c"layer"];
    msg![(); layer, c"setCornerRadius:", 8.0 => f64];
    msg![(); layer, c"setMasksToBounds:", true => bool];

    let title = label(bar, Rect { x: 76.0, y: 104.0, w: pw - 76.0 - 46.0, h: 20.0 }, 2, bold, c"labelColor");
    let artist = label(bar, Rect { x: 76.0, y: 85.0, w: pw - 76.0 - 46.0, h: 18.0 }, 2, small, c"secondaryLabelColor");
    let status = label(bar, Rect { x: 76.0, y: 68.0, w: pw - 76.0 - 10.0, h: 14.0 }, 2, tiny, c"tertiaryLabelColor");
    let t_cur = label(bar, Rect { x: 10.0, y: 44.0, w: 44.0, h: 16.0 }, 0, digits, c"secondaryLabelColor");
    let t_dur = label(bar, Rect { x: pw - 54.0, y: 44.0, w: 44.0, h: 16.0 }, 1, digits, c"secondaryLabelColor");
    msg![(); t_dur, c"setAlignment:", ALIGN_RIGHT => usize];
    set_text(t_cur, "0:00");
    set_text(t_dur, "0:00");

    let seek = msg![Id; cls(c"NSSlider"), c"sliderWithValue:minValue:maxValue:target:action:",
        0.0 => f64, 0.0 => f64, 1.0 => f64, delegate => Id, sel(c"onSeek:") => Sel];
    place(bar, seek, Rect { x: 56.0, y: 42.0, w: pw - 112.0, h: 20.0 }, 2);
    msg![(); seek, c"setContinuous:", false => bool];

    // Невидимая кнопка поверх обложки и названия: открывает страницу трека.
    let open_np = msg![Id; cls(c"NSButton"), c"buttonWithTitle:target:action:", ns("") => Id, delegate => Id, sel(c"onNowPlaying:") => Sel];
    msg![(); open_np, c"setTransparent:", true => bool];
    place(bar, open_np, Rect { x: 6.0, y: 66.0, w: pw - 56.0, h: 62.0 }, 2);
    let like_btn = button(bar, "heart", c"onLike:", Rect { x: pw - 42.0, y: 92.0, w: 32.0, h: 32.0 }, 1);
    let control = |icon: &str, action: &CStr, dx: f64| {
        button(bar, icon, action, Rect { x: pw / 2.0 + dx, y: 5.0, w: 40.0, h: 32.0 }, 1 | 4)
    };
    let eq_btn = button(bar, "slider.vertical.3", c"onEqToggle:", Rect { x: 8.0, y: 5.0, w: 36.0, h: 32.0 }, 0);
    let shuffle_btn = control("shuffle", c"onShuffle:", -120.0);
    control("backward.fill", c"onPrev:", -70.0);
    let play_btn = control("play.fill", c"onPlayPause:", -20.0);
    control("forward.fill", c"onNext:", 30.0);
    let repeat_btn = control("repeat", c"onRepeat:", 80.0);

    // YTM_MUTE=1 — беззвучный прогон для самопроверки.
    let volume = if std::env::var_os("YTM_MUTE").is_some() { 0.0 } else { load_pref("volume", 1.0) };
    let vol = msg![Id; cls(c"NSSlider"), c"sliderWithValue:minValue:maxValue:target:action:",
        volume => f64, 0.0 => f64, 1.0 => f64, delegate => Id, sel(c"onVolume:") => Sel];
    place(bar, vol, Rect { x: pw - 74.0, y: 11.0, w: 64.0, h: 20.0 }, 1);

    // Панель эквалайзера: всплывает над нижней панелью по кнопке.
    let (eq_panel, eq_box) = glass_panel(root, Rect { x: 8.0, y: 150.0, w: pw, h: 172.0 }, 2, 18.0);
    msg![(); eq_panel, c"setHidden:", std::env::var_os("YTM_EQ").is_none() => bool];
    let presets = msg![Id; msg![Id; cls(c"NSPopUpButton"), c"alloc"], c"initWithFrame:pullsDown:",
        Rect { x: 10.0, y: 138.0, w: 180.0, h: 26.0 } => Rect, false => bool];
    for (ru, en, _) in eq::PRESETS {
        msg![(); presets, c"addItemWithTitle:", ns(tr(ru, en)) => Id];
    }
    msg![(); presets, c"setTarget:", delegate => Id];
    msg![(); presets, c"setAction:", sel(c"onEqPreset:") => Sel];
    msg![(); eq_box, c"addSubview:", presets => Id];
    button(eq_box, "xmark", c"onEqToggle:", Rect { x: pw - 38.0, y: 138.0, w: 28.0, h: 26.0 }, 1);
    let step = (pw - 28.0) / 10.0;
    let mut eq_sliders = [null_mut(); 10];
    for band in 0..10 {
        let db = load_pref(&format!("eq{band}"), 0.0);
        eq::set_gain(band, db);
        let slider = msg![Id; cls(c"NSSlider"), c"sliderWithValue:minValue:maxValue:target:action:",
            db => f64, -eq::MAX_DB => f64, eq::MAX_DB => f64, delegate => Id, sel(c"onEq:") => Sel];
        msg![(); slider, c"setVertical:", true => bool];
        msg![(); slider, c"setTag:", band as isize => isize];
        let x = 14.0 + step * band as f64 + (step - 22.0) / 2.0;
        place(eq_box, slider, Rect { x, y: 26.0, w: 22.0, h: 106.0 }, 0);
        let name = label(eq_box, Rect { x: 14.0 + step * band as f64, y: 6.0, w: step, h: 14.0 }, 0, tiny, c"secondaryLabelColor");
        msg![(); name, c"setAlignment:", ALIGN_CENTER => usize];
        set_text(name, eq::LABELS[band]);
        eq_sliders[band] = slider;
    }
    // Если сохранённые настройки совпадают с пресетом — показываем его название.
    let saved: Vec<f64> = (0..10).map(eq::gain).collect();
    if let Some(index) = eq::PRESETS.iter().position(|(_, _, gains)| gains[..] == saved[..]) {
        msg![(); presets, c"selectItemAtIndex:", index as isize => isize];
    }
    tint(eq_btn, !eq::is_flat());

    let players = [msg![Id; cls(c"AVPlayer"), c"new"], msg![Id; cls(c"AVPlayer"), c"new"]];
    for p in players {
        msg![(); p, c"setVolume:", volume as f32 => f32];
        // Файлы локальные, ждать буферизации незачем; заодно это условие запуска по системным часам.
        msg![(); p, c"setAutomaticallyWaitsToMinimizeStalling:", false => bool];
    }
    // YTM_QUALITY — для самопроверки; YTM_SAVE=<id плейлиста> — сохранить его для офлайна.
    let quality = std::env::var("YTM_QUALITY").ok().and_then(|q| q.parse().ok()).unwrap_or(load_pref("quality", 0.0));
    api::QUALITY.store((quality as u8).min(2), Relaxed);
    if let Ok(id) = std::env::var("YTM_SAVE") {
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(1)); // дождаться окна
            let title = if id == "VLLM" { tr("Понравившаяся музыка", "Liked Music").to_string() } else { id.clone() };
            offline::save(id, title, |message| {
                if debug() {
                    eprintln!("{message}");
                }
                st().status = message;
                poke();
            });
            st().library_stale = true;
        });
    }
    {
        let mut s = st();
        s.volume = volume;
        s.shuffle = load_pref("shuffle", 0.0) > 0.5;
        s.repeat = load_pref("repeat", 0.0) as u8 % 3;
    }

    let para = msg![Id; cls(c"NSMutableParagraphStyle"), c"new"];
    msg![(); para, c"setLineBreakMode:", 4 => usize];

    let _ = UI.set(Ui {
        window, search, back, tabs, table, art_column, title, artist, status, t_cur, t_dur, seek,
        play_btn, like_btn, shuffle_btn, repeat_btn, eq_btn, eq_panel, eq_sliders, cover, scroll, tint: backdrop,
        np, np_cover, np_title, np_artist, np_next, np_save, np_like, np_lyrics, np_text, np_lyrics_btn, players, delegate, para,
    });
    for _ in 0..4 {
        std::thread::spawn(image_worker);
    }

    msg![Id; cls(c"NSTimer"), c"scheduledTimerWithTimeInterval:target:selector:userInfo:repeats:",
        0.5 => f64, delegate => Id, sel(c"onTick:") => Sel, null_mut() => Id, true => bool];
    // Текст песни идёт за музыкой: строка меняется чаще, чем тикает основной таймер.
    msg![Id; cls(c"NSTimer"), c"scheduledTimerWithTimeInterval:target:selector:userInfo:repeats:",
        0.1 => f64, delegate => Id, sel(c"onLyricsTick:") => Sel, null_mut() => Id, true => bool];
    let notifications = msg![Id; cls(c"NSNotificationCenter"), c"defaultCenter"];
    msg![(); notifications, c"addObserver:selector:name:object:",
        delegate => Id, sel(c"onLyricsScroll:") => Sel, unsafe { NSScrollViewDidLiveScrollNotification } => Id, np_lyrics => Id];
    msg![(); notifications, c"addObserver:selector:name:object:",
        delegate => Id, sel(c"onEnded:") => Sel, unsafe { AVPlayerItemDidPlayToEndTimeNotification } => Id, null_mut() => Id];

    let remote = msg![Id; cls(c"MPRemoteCommandCenter"), c"sharedCommandCenter"];
    for (command, action) in [
        (c"togglePlayPauseCommand", c"remoteToggle:"),
        (c"playCommand", c"remotePlay:"),
        (c"pauseCommand", c"remotePause:"),
        (c"nextTrackCommand", c"remoteNext:"),
        (c"previousTrackCommand", c"remotePrev:"),
    ] {
        msg![(); msg![Id; remote, command], c"addTarget:action:", delegate => Id, sel(action) => Sel];
    }

    msg![(); window, c"makeKeyAndOrderFront:", null_mut() => Id];
    msg![(); app, c"activateIgnoringOtherApps:", true => bool];

    // Для самопроверки: YTM_TEST="запрос" — найти и сразу включить первый трек;
    // YTM_TAB=2 — открыть при запуске указанную вкладку; YTM_OPEN=<id> — открыть страницу;
    // YTM_LOGIN=1 — сразу показать окно входа; YTM_EQ=1 — показать панель эквалайзера;
    // YTM_NP=1 — открыть страницу трека, как только он заиграет.
    if std::env::var_os("YTM_LYRICS").is_some() {
        LYRICS_OPEN.store(true, Relaxed);
    }
    if let Ok(query) = std::env::var("YTM_TEST") {
        let mut s = st();
        s.autoplay = true;
        s.tab = SEARCH;
        drop(s);
        set_text(search, &query);
        open_page(SEARCH, "@search".into(), query, true);
    } else {
        select_tab(std::env::var("YTM_TAB").ok().and_then(|t| t.parse().ok()).filter(|t| *t <= QUEUE).unwrap_or(HOME));
    }
    if let Ok(id) = std::env::var("YTM_OPEN") {
        open_page(HOME, id, "Test".into(), false);
    }
    if std::env::var_os("YTM_LOGIN").is_some() {
        login::start(delegate);
    }
    msg![(); app, c"run"];
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(i: usize, artist: &str) -> Track {
        Track { id: format!("t{i}"), title: String::new(), artist: artist.into(), dur: 0, thumb: String::new(), liked: false }
    }

    #[test]
    fn shuffle_keeps_all_spreads_artists_and_delays_heard() {
        // 40 треков одного исполнителя и 60 разных: подряд один исполнитель почти не идёт.
        let original: Vec<Track> =
            (0..100).map(|i| if i < 40 { track(i, "Same") } else { track(i, &format!("a{i}")) }).collect();
        let heard: VecDeque<String> = (40..60).map(|i| format!("t{i}")).collect();
        let mut first = HashSet::new();
        for _ in 0..200 {
            let mut t = original.clone();
            shuffle_tracks(&mut t, &heard);
            let mut ids: Vec<&str> = t.iter().map(|x| x.id.as_str()).collect();
            first.insert(ids[0].to_string());
            let pairs = t[..80].windows(2).filter(|w| w[0].artist == w[1].artist).count();
            assert!(pairs <= 6, "одинаковых соседей: {pairs}");
            // Недавно игравшие — только в хвосте.
            assert!(t[..80].iter().all(|x| !heard.contains(&x.id)));
            ids.sort();
            ids.dedup();
            assert_eq!(ids.len(), 100);
        }
        assert!(first.len() > 30, "первый трек слишком предсказуем: {}", first.len());
    }
}
