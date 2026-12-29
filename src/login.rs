//! Вход в аккаунт Google: отдельное окно с системным WebView.
//! WebKit подгружается только на время входа и после него полностью выгружается из памяти.
use crate::msg;
use crate::objc::*;
use std::ffi::{c_char, c_void};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicPtr, Ordering::Relaxed};

static WINDOW: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static WEB_VIEW: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static DELEGATE: AtomicPtr<c_void> = AtomicPtr::new(null_mut());

const LOGIN_URL: &str = "https://accounts.google.com/ServiceLogin?service=youtube&continue=https%3A%2F%2Fmusic.youtube.com%2F";
// Google не пускает входить из «встроенных» браузеров, поэтому представляемся Safari.
const USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.5 Safari/605.1.15";

unsafe extern "C" {
    fn dlopen(path: *const c_char, mode: i32) -> *mut c_void;
    static _NSConcreteGlobalBlock: c_void;
}

/// Блок Objective-C без захваченных переменных: `^(NSArray *cookies) { ... }`.
#[repr(C)]
struct Block {
    isa: *const c_void,
    flags: i32,
    reserved: i32,
    invoke: extern "C" fn(*mut c_void, Id),
    descriptor: *const [usize; 2],
}

pub fn start(delegate: Id) {
    let existing = WINDOW.load(Relaxed);
    if !existing.is_null() {
        msg![(); existing, c"makeKeyAndOrderFront:", null_mut() => Id];
        return;
    }
    unsafe { dlopen(c"/System/Library/Frameworks/WebKit.framework/WebKit".as_ptr(), 2) };
    DELEGATE.store(delegate, Relaxed);

    let frame = Rect { x: 0.0, y: 0.0, w: 480.0, h: 680.0 };
    let window = msg![Id; msg![Id; cls(c"NSWindow"), c"alloc"], c"initWithContentRect:styleMask:backing:defer:",
        frame => Rect, 11 => usize, 2 => usize, false => bool];
    msg![(); window, c"setReleasedWhenClosed:", false => bool];
    msg![(); window, c"setTitle:", ns("Вход в аккаунт Google") => Id];
    msg![(); window, c"setDelegate:", delegate => Id];
    msg![(); window, c"center"];

    // Хранилище только в памяти: после входа в WebKit ничего не остаётся.
    let config = msg![Id; cls(c"WKWebViewConfiguration"), c"new"];
    let store = msg![Id; cls(c"WKWebsiteDataStore"), c"nonPersistentDataStore"];
    msg![(); config, c"setWebsiteDataStore:", store => Id];
    let web_view = msg![Id; msg![Id; cls(c"WKWebView"), c"alloc"], c"initWithFrame:configuration:",
        frame => Rect, config => Id];
    msg![(); config, c"release"];
    msg![(); web_view, c"setCustomUserAgent:", ns(USER_AGENT) => Id];
    msg![(); web_view, c"setNavigationDelegate:", delegate => Id];
    msg![(); window, c"setContentView:", web_view => Id];
    // YTM_LOGIN_URL — подмена адреса для самопроверки.
    let address = std::env::var("YTM_LOGIN_URL").unwrap_or_else(|_| LOGIN_URL.to_string());
    let url = msg![Id; cls(c"NSURL"), c"URLWithString:", ns(&address) => Id];
    msg![Id; web_view, c"loadRequest:", msg![Id; cls(c"NSURLRequest"), c"requestWithURL:", url => Id] => Id];

    WINDOW.store(window, Relaxed);
    WEB_VIEW.store(web_view, Relaxed);
    msg![(); window, c"makeKeyAndOrderFront:", null_mut() => Id];
}

/// Страница загрузилась. Если мы уже на music.youtube.com — проверяем, появилась ли сессия.
pub extern "C" fn nav_finished(_: Id, _: Sel, web_view: Id, _navigation: Id) {
    let url = from_ns(msg![Id; msg![Id; web_view, c"URL"], c"absoluteString"]);
    if !url.starts_with("https://music.youtube.com") {
        return;
    }
    static DESCRIPTOR: [usize; 2] = [0, size_of::<Block>()];
    let block = Box::leak(Box::new(Block {
        isa: &raw const _NSConcreteGlobalBlock,
        flags: 1 << 28, // глобальный блок: копирование и освобождение ничего не делают
        reserved: 0,
        invoke: cookies_ready,
        descriptor: &DESCRIPTOR,
    }));
    let store = msg![Id; msg![Id; msg![Id; web_view, c"configuration"], c"websiteDataStore"], c"httpCookieStore"];
    msg![(); store, c"getAllCookies:", block as *mut Block => *mut Block];
}

extern "C" fn cookies_ready(_block: *mut c_void, cookies: Id) {
    let (mut pairs, mut sapisid) = (Vec::new(), String::new());
    for i in 0..msg![usize; cookies, c"count"] {
        let c = msg![Id; cookies, c"objectAtIndex:", i => usize];
        if !from_ns(msg![Id; c, c"domain"]).ends_with("youtube.com") {
            continue;
        }
        let (name, value) = (from_ns(msg![Id; c, c"name"]), from_ns(msg![Id; c, c"value"]));
        if name == "SAPISID" || (name == "__Secure-3PAPISID" && sapisid.is_empty()) {
            sapisid = value.clone();
        }
        pairs.push(format!("{name}={value}"));
    }
    if std::env::var_os("YTM_DEBUG").is_some() {
        eprintln!("login: cookies for youtube.com = {}, signed in = {}", pairs.len(), !sapisid.is_empty());
    }
    if sapisid.is_empty() {
        return; // ещё не вошли
    }
    crate::api::set_session(pairs.join("; "), sapisid);
    // Закрываем окно уже после выхода из колбэка WebKit.
    let delegate = DELEGATE.load(Relaxed);
    msg![(); delegate, c"performSelector:withObject:afterDelay:", sel(c"loginDone:") => Sel, null_mut() => Id, 0.0 => f64];
}

pub fn close() {
    let window = WINDOW.load(Relaxed);
    if !window.is_null() {
        msg![(); window, c"close"]; // вызовет will_close
    }
}

/// Окно входа закрывается (после входа или вручную): освобождаем WebView.
pub extern "C" fn will_close(_: Id, _: Sel, _note: Id) {
    let delegate = DELEGATE.load(Relaxed);
    msg![(); delegate, c"performSelector:withObject:afterDelay:", sel(c"loginCleanup:") => Sel, null_mut() => Id, 0.0 => f64];
}

pub extern "C" fn cleanup(_: Id, _: Sel, _: Id) {
    let window = WINDOW.swap(null_mut(), Relaxed);
    let web_view = WEB_VIEW.swap(null_mut(), Relaxed);
    if window.is_null() {
        return;
    }
    msg![(); web_view, c"setNavigationDelegate:", null_mut() => Id];
    msg![(); window, c"setDelegate:", null_mut() => Id];
    msg![(); window, c"release"];
    msg![(); web_view, c"release"];
}
