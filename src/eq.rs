//! Эквалайзер: 10 полос, обрабатывает звук прямо в конвейере системного плеера
//! (MTAudioProcessingTap). Каждая полоса — пиковый фильтр второго порядка.
use crate::msg;
use crate::objc::*;
use std::ffi::c_void;
use std::sync::atomic::{AtomicI32, AtomicU32, Ordering::Relaxed};

pub const BANDS: [f64; 10] = [32.0, 64.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0];
pub const LABELS: [&str; 10] = ["32", "64", "125", "250", "500", "1k", "2k", "4k", "8k", "16k"];
pub const MAX_DB: f64 = 12.0;
const Q: f64 = 1.41;

/// (название ru, название en, усиление по полосам в дБ)
pub const PRESETS: [(&str, &str, [f64; 10]); 7] = [
    ("Ровно", "Flat", [0.0; 10]),
    ("Бас", "Bass boost", [6.0, 5.0, 4.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("Рок", "Rock", [5.0, 4.0, 2.0, 0.0, -1.0, -1.0, 1.0, 3.0, 4.0, 5.0]),
    ("Поп", "Pop", [-1.0, 0.0, 2.0, 3.0, 4.0, 3.0, 1.0, 0.0, -1.0, -1.0]),
    ("Вокал", "Vocal", [-3.0, -2.0, 0.0, 2.0, 4.0, 4.0, 3.0, 1.0, 0.0, -1.0]),
    ("Электроника", "Electronic", [5.0, 4.0, 1.0, 0.0, -2.0, 1.0, 0.0, 2.0, 4.0, 5.0]),
    ("Верха", "Treble boost", [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 4.0, 5.0, 6.0]),
];

// Усиления в десятых долях дБ; VERSION растёт при каждом изменении, чтобы звуковой поток
// пересчитал коэффициенты.
static GAINS: [AtomicI32; 10] = [const { AtomicI32::new(0) }; 10];
static VERSION: AtomicU32 = AtomicU32::new(1);

pub fn set_gain(band: usize, db: f64) {
    GAINS[band].store((db.clamp(-MAX_DB, MAX_DB) * 10.0).round() as i32, Relaxed);
    VERSION.fetch_add(1, Relaxed);
}

pub fn gain(band: usize) -> f64 {
    GAINS[band].load(Relaxed) as f64 / 10.0
}

pub fn is_flat() -> bool {
    GAINS.iter().all(|g| g.load(Relaxed) == 0)
}

// ---------- системные типы ----------

#[repr(C)]
struct StreamFormat {
    sample_rate: f64,
    format_id: u32,
    format_flags: u32,
    bytes_per_packet: u32,
    frames_per_packet: u32,
    bytes_per_frame: u32,
    channels: u32,
    bits_per_channel: u32,
    reserved: u32,
}

#[repr(C)]
struct AudioBuffer {
    channels: u32,
    byte_size: u32,
    data: *mut f32,
}

#[repr(C)]
struct AudioBufferList {
    count: u32,
    buffers: [AudioBuffer; 1], // на деле `count` штук
}

type Tap = *mut c_void;

/// В заголовке MediaToolbox структура объявлена под `#pragma pack(4)`.
#[repr(C, packed(4))]
struct Callbacks {
    version: i32,
    client_info: *mut c_void,
    init: extern "C" fn(Tap, *mut c_void, *mut *mut c_void),
    finalize: extern "C" fn(Tap),
    prepare: extern "C" fn(Tap, isize, *const StreamFormat),
    unprepare: extern "C" fn(Tap),
    process: extern "C" fn(Tap, isize, u32, *mut AudioBufferList, *mut isize, *mut u32),
}
unsafe impl Sync for Callbacks {}

#[link(name = "MediaToolbox", kind = "framework")]
unsafe extern "C" {
    fn MTAudioProcessingTapCreate(allocator: *const c_void, callbacks: *const Callbacks, flags: u32, tap: *mut Tap) -> i32;
    fn MTAudioProcessingTapGetStorage(tap: Tap) -> *mut c_void;
    fn MTAudioProcessingTapGetSourceAudio(
        tap: Tap, frames: isize, buffers: *mut AudioBufferList, flags: *mut u32, time_range: *mut c_void, frames_out: *mut isize,
    ) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(object: *const c_void);
}

// ---------- обработка ----------

const MAX_CHANNELS: usize = 8;

struct TapState {
    rate: f64,
    supported: bool, // 32-битный float — единственный формат, который отдаёт плеер на практике
    interleaved: bool,
    channels: usize,
    version: u32,
    active: bool,
    logged: bool,
    preamp: f32,
    coefs: [[f32; 5]; 10],                  // b0 b1 b2 a1 a2
    memory: [[[f32; 2]; 10]; MAX_CHANNELS], // состояние фильтров по каналам
}

impl TapState {
    /// Пиковый фильтр по формулам из «Audio EQ Cookbook» (R. Bristow-Johnson).
    fn update(&mut self) {
        self.version = VERSION.load(Relaxed);
        let mut boost: f64 = 0.0;
        self.active = false;
        for (i, &freq) in BANDS.iter().enumerate() {
            let db = gain(i);
            boost = boost.max(db);
            if db == 0.0 || freq >= self.rate / 2.0 {
                self.coefs[i] = [1.0, 0.0, 0.0, 0.0, 0.0];
                continue;
            }
            self.active = true;
            let a = 10f64.powf(db / 40.0);
            let w = 2.0 * std::f64::consts::PI * freq / self.rate;
            let alpha = w.sin() / (2.0 * Q);
            let a0 = 1.0 + alpha / a;
            self.coefs[i] = [
                ((1.0 + alpha * a) / a0) as f32,
                (-2.0 * w.cos() / a0) as f32,
                ((1.0 - alpha * a) / a0) as f32,
                (-2.0 * w.cos() / a0) as f32,
                ((1.0 - alpha / a) / a0) as f32,
            ];
        }
        // Усиленные полосы поднимают общий уровень — приглушаем, чтобы не было перегруза.
        self.preamp = 10f64.powf(-boost * 0.7 / 20.0) as f32;
    }

    fn run(&mut self, channel: usize, samples: &mut [f32], step: usize) {
        let memory = &mut self.memory[channel.min(MAX_CHANNELS - 1)];
        for sample in samples.iter_mut().step_by(step) {
            let mut x = *sample;
            for (c, z) in self.coefs.iter().zip(memory.iter_mut()) {
                let y = c[0] * x + z[0];
                z[0] = c[1] * x - c[3] * y + z[1];
                z[1] = c[2] * x - c[4] * y;
                x = y;
            }
            *sample = (x * self.preamp).clamp(-1.0, 1.0);
        }
    }
}

extern "C" fn tap_init(_: Tap, _: *mut c_void, storage: *mut *mut c_void) {
    let state = Box::new(TapState {
        rate: 44100.0, supported: false, interleaved: false, channels: 2, version: 0, active: false,
        logged: false, preamp: 1.0, coefs: [[1.0, 0.0, 0.0, 0.0, 0.0]; 10], memory: [[[0.0; 2]; 10]; MAX_CHANNELS],
    });
    unsafe { *storage = Box::into_raw(state) as *mut c_void };
}

extern "C" fn tap_finalize(tap: Tap) {
    unsafe { drop(Box::from_raw(MTAudioProcessingTapGetStorage(tap) as *mut TapState)) };
}

extern "C" fn tap_prepare(tap: Tap, _max_frames: isize, format: *const StreamFormat) {
    let (state, format) = unsafe { (&mut *(MTAudioProcessingTapGetStorage(tap) as *mut TapState), &*format) };
    state.rate = format.sample_rate;
    state.channels = format.channels as usize;
    state.supported = format.format_id == u32::from_be_bytes(*b"lpcm") && format.format_flags & 1 != 0 && format.bits_per_channel == 32;
    state.interleaved = format.format_flags & (1 << 5) == 0;
    state.memory = [[[0.0; 2]; 10]; MAX_CHANNELS];
    state.version = 0;
    if std::env::var_os("YTM_DEBUG").is_some() {
        eprintln!("eq: rate={} channels={} supported={} interleaved={}", state.rate, state.channels, state.supported, state.interleaved);
    }
}

extern "C" fn tap_unprepare(_: Tap) {}

extern "C" fn tap_process(tap: Tap, frames: isize, _flags: u32, list: *mut AudioBufferList, frames_out: *mut isize, flags_out: *mut u32) {
    unsafe {
        if MTAudioProcessingTapGetSourceAudio(tap, frames, list, flags_out, std::ptr::null_mut(), frames_out) != 0 {
            return;
        }
        let state = &mut *(MTAudioProcessingTapGetStorage(tap) as *mut TapState);
        if !state.supported {
            return;
        }
        if state.version != VERSION.load(Relaxed) {
            state.update();
        }
        if !state.active {
            return;
        }
        if !state.logged {
            state.logged = true;
            if std::env::var_os("YTM_DEBUG").is_some() {
                eprintln!("eq: processing {frames} frames per call, preamp={:.2}", state.preamp);
            }
        }
        let buffers = std::slice::from_raw_parts_mut((*list).buffers.as_mut_ptr(), (*list).count as usize);
        for (index, buffer) in buffers.iter_mut().enumerate() {
            if buffer.data.is_null() {
                continue;
            }
            let samples = std::slice::from_raw_parts_mut(buffer.data, buffer.byte_size as usize / 4);
            if state.interleaved {
                let channels = state.channels.max(1);
                for ch in 0..channels {
                    state.run(ch, &mut samples[ch..], channels);
                }
            } else {
                state.run(index, samples, 1);
            }
        }
    }
}

static CALLBACKS: Callbacks = Callbacks {
    version: 0,
    client_info: std::ptr::null_mut(),
    init: tap_init,
    finalize: tap_finalize,
    prepare: tap_prepare,
    unprepare: tap_unprepare,
    process: tap_process,
};

/// Подключить эквалайзер к элементу плеера (asset должен быть локальным файлом).
pub fn attach(item: Id, asset: Id) {
    let tracks = msg![Id; asset, c"tracksWithMediaType:", ns("soun") => Id];
    if tracks.is_null() || msg![usize; tracks, c"count"] == 0 {
        return;
    }
    let track = msg![Id; tracks, c"objectAtIndex:", 0 => usize];
    let mut tap: Tap = std::ptr::null_mut();
    // 2 = после встроенных эффектов плеера (громкость и т.п.)
    if unsafe { MTAudioProcessingTapCreate(std::ptr::null(), &CALLBACKS, 2, &mut tap) } != 0 || tap.is_null() {
        return;
    }
    let params = msg![Id; cls(c"AVMutableAudioMixInputParameters"), c"audioMixInputParametersWithTrack:", track => Id];
    msg![(); params, c"setAudioTapProcessor:", tap => Tap];
    let mix = msg![Id; cls(c"AVMutableAudioMix"), c"audioMix"];
    msg![(); mix, c"setInputParameters:", msg![Id; cls(c"NSArray"), c"arrayWithObject:", params => Id] => Id];
    msg![(); item, c"setAudioMix:", mix => Id];
    unsafe { CFRelease(tap) };
}
