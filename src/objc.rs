//! Минимальная обвязка над Objective-C runtime: без сторонних крейтов.
use std::ffi::{CStr, CString, c_char, c_void};

pub type Id = *mut c_void;
pub type Sel = *const c_void;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[repr(C)]
pub struct Size {
    pub w: f64,
    pub h: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Range {
    pub loc: usize,
    pub len: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct CMTime {
    pub value: i64,
    pub timescale: i32,
    pub flags: u32,
    pub epoch: i64,
}

impl CMTime {
    pub fn from_secs(s: f64) -> Self {
        CMTime { value: (s * 1_000_000.0) as i64, timescale: 1_000_000, flags: 1, epoch: 0 }
    }
    /// Секунды; 0 для невалидного/неопределённого времени.
    pub fn secs(self) -> f64 {
        if self.flags == 1 && self.timescale != 0 { self.value as f64 / self.timescale as f64 } else { 0.0 }
    }
}

#[link(name = "objc")]
unsafe extern "C" {
    pub fn objc_getClass(name: *const c_char) -> Id;
    pub fn sel_registerName(name: *const c_char) -> Sel;
    pub fn objc_msgSend();
    pub fn objc_allocateClassPair(superclass: Id, name: *const c_char, extra: usize) -> Id;
    pub fn class_addMethod(cls: Id, sel: Sel, imp: *const c_void, types: *const c_char) -> bool;
    pub fn objc_registerClassPair(cls: Id);
    pub fn class_getMethodImplementation(cls: Id, sel: Sel) -> *const c_void;
    pub fn objc_autoreleasePoolPush() -> *mut c_void;
    pub fn objc_autoreleasePoolPop(pool: *mut c_void);
}

#[link(name = "AppKit", kind = "framework")]
#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {
    pub static AVPlayerItemDidPlayToEndTimeNotification: Id;
    pub static NSScrollViewDidLiveScrollNotification: Id;
    pub fn NSRectFillUsingOperation(rect: Rect, operation: usize);
}

#[link(name = "CoreMedia", kind = "framework")]
unsafe extern "C" {
    pub fn CMClockGetHostTimeClock() -> *mut c_void;
    pub fn CMClockGetTime(clock: *mut c_void) -> CMTime;
}

#[link(name = "MediaPlayer", kind = "framework")]
unsafe extern "C" {
    pub static MPMediaItemPropertyTitle: Id;
    pub static MPMediaItemPropertyArtist: Id;
    pub static MPMediaItemPropertyPlaybackDuration: Id;
    pub static MPNowPlayingInfoPropertyElapsedPlaybackTime: Id;
    pub static MPNowPlayingInfoPropertyPlaybackRate: Id;
}

/// `msg![ТипВозврата; объект, c"селектор:", аргумент => Тип, ...]`
#[macro_export]
macro_rules! msg {
    ($ret:ty; $obj:expr, $sel:expr $(, $arg:expr => $t:ty)* $(,)?) => {{
        #[allow(unused_unsafe)]
        unsafe {
            let f: unsafe extern "C" fn($crate::objc::Id, $crate::objc::Sel $(, $t)*) -> $ret =
                std::mem::transmute($crate::objc::objc_msgSend as unsafe extern "C" fn());
            f($obj, $crate::objc::sel($sel) $(, $arg)*)
        }
    }};
}

pub fn sel(name: &CStr) -> Sel {
    unsafe { sel_registerName(name.as_ptr()) }
}

pub fn cls(name: &CStr) -> Id {
    unsafe { objc_getClass(name.as_ptr()) }
}

/// Rust-строка -> NSString (autoreleased).
pub fn ns(s: &str) -> Id {
    let c = CString::new(s.replace('\0', "")).unwrap_or_default();
    msg![Id; cls(c"NSString"), c"stringWithUTF8String:", c.as_ptr() => *const c_char]
}

/// NSString -> Rust-строка.
pub fn from_ns(s: Id) -> String {
    if s.is_null() {
        return String::new();
    }
    let p = msg![*const c_char; s, c"UTF8String"];
    if p.is_null() { String::new() } else { unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned() }
}

pub fn add_method(class: Id, name: &CStr, imp: *const c_void, types: &CStr) {
    unsafe { class_addMethod(class, sel(name), imp, types.as_ptr()) };
}

/// HTTP-запрос средствами системы, внутри процесса: соединения переиспользуются,
/// ничего не попадает ни в список процессов, ни в куки-хранилище, ни в дисковый кеш.
/// Вызывать из фонового потока. Возвращает тело ответа при статусе 2xx.
pub fn http(url: &str, headers: &[(&str, String)], body: Option<&[u8]>) -> Option<Vec<u8>> {
    unsafe {
        let pool = objc_autoreleasePoolPush();
        let result = (|| {
            let nsurl = msg![Id; cls(c"NSURL"), c"URLWithString:", ns(url) => Id];
            if nsurl.is_null() {
                return None;
            }
            let req = msg![Id; cls(c"NSMutableURLRequest"), c"requestWithURL:", nsurl => Id];
            msg![(); req, c"setHTTPShouldHandleCookies:", false => bool];
            msg![(); req, c"setCachePolicy:", 1 => usize]; // не читать локальный кеш
            msg![(); req, c"setTimeoutInterval:", 20.0 => f64];
            for (name, value) in headers {
                msg![(); req, c"setValue:forHTTPHeaderField:", ns(value) => Id, ns(name) => Id];
            }
            if let Some(body) = body {
                msg![(); req, c"setHTTPMethod:", ns("POST") => Id];
                let data = msg![Id; cls(c"NSData"), c"dataWithBytes:length:", body.as_ptr() => *const u8, body.len() => usize];
                msg![(); req, c"setHTTPBody:", data => Id];
            }
            let mut response: Id = std::ptr::null_mut();
            let data = msg![Id; cls(c"NSURLConnection"), c"sendSynchronousRequest:returningResponse:error:",
                req => Id, &mut response => *mut Id, std::ptr::null_mut() => *mut Id];
            if data.is_null() || response.is_null() {
                return None;
            }
            let status = msg![isize; response, c"statusCode"];
            if !(200..300).contains(&status) {
                return None;
            }
            let (ptr, len) = (msg![*const u8; data, c"bytes"], msg![usize; data, c"length"]);
            Some(if len == 0 { Vec::new() } else { std::slice::from_raw_parts(ptr, len).to_vec() })
        })();
        objc_autoreleasePoolPop(pool);
        result
    }
}

/// Отключить общий дисковый кеш ответов (в нём оседало бы содержимое медиатеки).
pub fn disable_http_cache() {
    let cache = msg![Id; msg![Id; cls(c"NSURLCache"), c"alloc"], c"initWithMemoryCapacity:diskCapacity:diskPath:",
        0 => usize, 0 => usize, std::ptr::null_mut() => Id];
    msg![(); cls(c"NSURLCache"), c"setSharedURLCache:", cache => Id];
}

#[repr(C)]
pub struct EdgeInsets {
    pub top: f64,
    pub left: f64,
    pub bottom: f64,
    pub right: f64,
}

/// Русский ли интерфейс: явный выбор в настройках (ключ `lang`), иначе — по языку системы.
/// От этого же зависит язык ответов YouTube Music.
pub fn is_ru() -> bool {
    static RU: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *RU.get_or_init(|| {
        let defaults = msg![Id; cls(c"NSUserDefaults"), c"standardUserDefaults"];
        let chosen = from_ns(msg![Id; defaults, c"stringForKey:", ns("lang") => Id]);
        if !chosen.is_empty() {
            return chosen == "ru";
        }
        let languages = msg![Id; cls(c"NSLocale"), c"preferredLanguages"];
        from_ns(msg![Id; languages, c"firstObject"]).starts_with("ru")
    })
}

/// Строка интерфейса на языке системы.
pub fn tr(ru: &'static str, en: &'static str) -> &'static str {
    if is_ru() { ru } else { en }
}

// Коды выравнивания текста различаются между архитектурами.
#[cfg(target_arch = "aarch64")]
pub const ALIGN_CENTER: usize = 1;
#[cfg(target_arch = "aarch64")]
pub const ALIGN_RIGHT: usize = 2;
#[cfg(not(target_arch = "aarch64"))]
pub const ALIGN_CENTER: usize = 2;
#[cfg(not(target_arch = "aarch64"))]
pub const ALIGN_RIGHT: usize = 1;
