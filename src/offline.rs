//! Офлайн: плейлисты и альбомы, сохранённые на диск целиком.
//! Файлы лежат в `~/Library/Application Support/RusTube Music/offline`:
//! `<id трека>.m4a`, `covers/<sha1 адреса>.jpg` и `index.json` со списком сохранённого.
use crate::api::{self, Row, Track};
use crate::objc::tr;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

const WORKERS: usize = 3;

pub struct Saved {
    pub id: String,
    pub title: String,
    pub tracks: Vec<Track>,
}

/// Защищает index.json от одновременной записи из нескольких потоков.
static INDEX: Mutex<()> = Mutex::new(());
/// Списки, скачивание которых надо остановить (их удалили).
static CANCELLED: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// Служебный список для треков, сохранённых поодиночке.
pub const SINGLES: &str = "singles";

pub fn dir() -> PathBuf {
    api::support_dir("RusTube Music").join("offline")
}

pub fn path(id: &str) -> PathBuf {
    dir().join(format!("{id}.m4a"))
}

pub fn has(id: &str) -> bool {
    path(id).exists()
}

pub fn cover_path(url: &str) -> PathBuf {
    dir().join("covers").join(format!("{}.jpg", api::sha1_hex(url)))
}

fn read() -> Vec<Saved> {
    let Ok(text) = std::fs::read(dir().join("index.json")) else { return Vec::new() };
    let Ok(v) = serde_json::from_slice::<Value>(&text) else { return Vec::new() };
    let text = |v: &Value| v.as_str().unwrap_or("").to_string();
    v["playlists"]
        .as_array()
        .map(|lists| {
            lists
                .iter()
                .map(|p| Saved {
                    id: text(&p["id"]),
                    title: text(&p["title"]),
                    tracks: p["tracks"]
                        .as_array()
                        .map(|tracks| {
                            tracks
                                .iter()
                                .map(|t| Track {
                                    id: text(&t["id"]),
                                    title: text(&t["title"]),
                                    artist: text(&t["artist"]),
                                    dur: t["dur"].as_u64().unwrap_or(0) as u32,
                                    thumb: text(&t["thumb"]),
                                    liked: false,
                                })
                                .collect()
                        })
                        .unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn write(lists: &[Saved]) {
    let value = json!({"playlists": lists.iter().map(|p| json!({
        "id": p.id, "title": p.title,
        "tracks": p.tracks.iter().map(|t| json!({
            "id": t.id, "title": t.title, "artist": t.artist, "dur": t.dur, "thumb": t.thumb,
        })).collect::<Vec<_>>(),
    })).collect::<Vec<_>>()});
    let _ = std::fs::create_dir_all(dir());
    // Сначала во временный файл, потом переименование: индекс не останется обрезанным.
    let tmp = dir().join("index.json.tmp");
    if std::fs::write(&tmp, value.to_string()).is_ok() {
        let _ = std::fs::rename(tmp, dir().join("index.json"));
    }
}

pub fn is_saved(id: &str) -> bool {
    read().iter().any(|p| p.id == id)
}

/// Точная длительность сохранённого трека (0 — неизвестна).
pub fn duration(track: &str) -> u32 {
    read().iter().flat_map(|p| p.tracks.iter()).find(|t| t.id == track).map_or(0, |t| t.dur)
}

/// Строки для медиатеки: сохранённые плейлисты.
pub fn links() -> Vec<Row> {
    read()
        .into_iter()
        .map(|p| {
            let ready = p.tracks.iter().filter(|t| has(&t.id)).count();
            let sub = if ready == p.tracks.len() {
                format!("{} {}", ready, tr("треков на диске", "tracks on disk"))
            } else {
                format!("{} / {} {}", ready, p.tracks.len(), tr("треков на диске", "tracks on disk"))
            };
            let thumb = p.tracks.first().map(|t| t.thumb.clone()).unwrap_or_default();
            Row::Link { id: format!("@offline:{}", p.id), title: p.title, sub, thumb }
        })
        .collect()
}

/// Треки сохранённого плейлиста — только те, что уже скачаны.
pub fn rows(id: &str) -> Option<Vec<Row>> {
    let lists = read();
    let saved = lists.iter().find(|p| p.id == id)?;
    Some(saved.tracks.iter().filter(|t| has(&t.id)).cloned().map(Row::Track).collect())
}

/// Сохранить плейлист или альбом на диск. Работает долго: вызывать из фонового потока.
/// `progress` получает строку состояния для показа пользователю.
pub fn save(id: String, title: String, progress: impl Fn(String) + Send + Sync + 'static) {
    progress(tr("Офлайн: читаю список треков…", "Offline: reading the track list…").to_string());
    // Весь список треков, включая страницы продолжения.
    let Some((mut rows, mut token)) = api::browse(&id) else {
        progress(tr("Офлайн: нет связи с YouTube Music", "Offline: cannot reach YouTube Music").to_string());
        return;
    };
    for _ in 0..60 {
        let Some(t) = token else { break };
        let Some((more, next)) = api::browse_more(&t) else { break };
        if more.is_empty() {
            break;
        }
        rows.extend(more);
        token = next;
    }
    let mut tracks: Vec<Track> = Vec::new();
    for row in rows {
        if let Row::Track(t) = row {
            if !tracks.iter().any(|x| x.id == t.id) {
                tracks.push(t);
            }
        }
    }
    if tracks.is_empty() {
        progress(tr("Офлайн: в плейлисте нет треков", "Offline: the playlist has no tracks").to_string());
        return;
    }
    download_all(id, title, tracks, progress);
}

/// Сохранить один трек: он попадает в общий список «Скачанные треки».
pub fn save_track(track: Track, progress: impl Fn(String) + Send + Sync + 'static) {
    let mut tracks = read().into_iter().find(|p| p.id == SINGLES).map(|p| p.tracks).unwrap_or_default();
    if !tracks.iter().any(|t| t.id == track.id) {
        tracks.push(track);
    }
    download_all(SINGLES.into(), tr("Скачанные треки", "Downloaded songs").into(), tracks, progress);
}

fn cancelled(list: &str) -> bool {
    CANCELLED.lock().unwrap().iter().any(|x| x == list)
}

/// Записать список в индекс и докачать недостающие файлы в несколько потоков.
fn download_all(id: String, title: String, tracks: Vec<Track>, progress: impl Fn(String) + Send + Sync + 'static) {
    CANCELLED.lock().unwrap().retain(|x| *x != id);
    {
        let _lock = INDEX.lock().unwrap();
        let mut lists = read();
        // Длительности уже скачанных треков сохраняем.
        let known: Vec<Track> = lists.iter().flat_map(|p| p.tracks.iter()).filter(|t| t.dur > 0).cloned().collect();
        let tracks = tracks
            .iter()
            .cloned()
            .map(|mut t| {
                if let Some(k) = known.iter().find(|k| k.id == t.id) {
                    t.dur = k.dur;
                }
                t
            })
            .collect();
        lists.retain(|p| p.id != id);
        lists.push(Saved { id: id.clone(), title: title.clone(), tracks });
        write(&lists);
    }
    let _ = std::fs::create_dir_all(dir().join("covers"));

    let total = tracks.len();
    let done = Arc::new(AtomicUsize::new(tracks.iter().filter(|t| has(&t.id)).count()));
    let failed = Arc::new(AtomicUsize::new(0));
    let todo: Vec<Track> = tracks.into_iter().filter(|t| !has(&t.id)).rev().collect();
    let todo = Arc::new(Mutex::new(todo));
    let progress = Arc::new(progress);
    let workers: Vec<_> = (0..WORKERS)
        .map(|_| {
            let (todo, done, failed, progress, list) = (todo.clone(), done.clone(), failed.clone(), progress.clone(), id.clone());
            std::thread::spawn(move || {
                loop {
                    if cancelled(&list) {
                        return;
                    }
                    let Some(track) = todo.lock().unwrap().pop() else { return };
                    match api::download_to(&track.id, &path(&track.id)) {
                        Ok(duration) => {
                            if cancelled(&list) {
                                // Пока трек качался, список удалили — не оставляем файл сиротой.
                                sweep(false);
                                return;
                            }
                            if let Some(bytes) = api::fetch(&track.thumb) {
                                let _ = std::fs::write(cover_path(&track.thumb), bytes);
                            }
                            if duration > 0 {
                                let _lock = INDEX.lock().unwrap();
                                let mut lists = read();
                                for t in lists.iter_mut().flat_map(|p| p.tracks.iter_mut()).filter(|t| t.id == track.id) {
                                    t.dur = duration;
                                }
                                write(&lists);
                            }
                            let n = done.fetch_add(1, Relaxed) + 1;
                            progress(format!("{}: {n} / {total}", tr("Офлайн", "Offline")));
                        }
                        Err(_) => {
                            failed.fetch_add(1, Relaxed);
                        }
                    }
                }
            })
        })
        .collect();
    for w in workers {
        let _ = w.join();
    }
    if cancelled(&id) {
        return;
    }
    let failed = failed.load(Relaxed);
    progress(if failed == 0 {
        format!("{}: {title}", tr("Сохранено для офлайна", "Saved for offline"))
    } else {
        format!("{}: {} / {total}, {} {failed}", tr("Офлайн", "Offline"), done.load(Relaxed), tr("не удалось скачать:", "failed:"))
    });
}

/// Удалить сохранённый список вместе с файлами, которые больше ничему не нужны.
pub fn remove(id: &str) {
    CANCELLED.lock().unwrap().push(id.to_string()); // остановить скачивание, если оно идёт
    {
        let _lock = INDEX.lock().unwrap();
        let mut lists = read();
        lists.retain(|p| p.id != id);
        write(&lists);
    }
    sweep(false);
}

/// Стереть из офлайн-папки всё, на что не ссылается индекс: треки и обложки удалённых списков.
/// `partials` — убрать и недокачанные файлы (только при запуске, когда ничего не качается).
pub fn sweep(partials: bool) {
    let _lock = INDEX.lock().unwrap();
    let lists = read();
    let tracks: Vec<&Track> = lists.iter().flat_map(|p| p.tracks.iter()).collect();
    let keep_track = |name: &str| tracks.iter().any(|t| name == format!("{}.m4a", t.id));
    let covers: Vec<PathBuf> = tracks.iter().map(|t| cover_path(&t.thumb)).collect();
    for (folder, is_cover) in [(dir(), false), (dir().join("covers"), true)] {
        let Ok(entries) = std::fs::read_dir(folder) else { continue };
        for e in entries.flatten() {
            let (path, name) = (e.path(), e.file_name().to_string_lossy().into_owned());
            let orphan = if is_cover {
                !covers.contains(&path)
            } else {
                (name.ends_with(".m4a") && !keep_track(&name)) || (partials && name.ends_with(".download"))
            };
            if orphan && path.is_file() {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}
