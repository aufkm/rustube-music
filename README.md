[![Stand With Ukraine](https://raw.githubusercontent.com/vshymanskyy/StandWithUkraine/main/banner-direct.svg)](https://vshymanskyy.github.io/StandWithUkraine/)

<p align="center"><img src="assets/banner.png" alt="RusTube Music" width="820"></p>

# RusTube Music 🇺🇦

A lightweight native YouTube Music player for macOS, written in Rust. Made in Ukraine.

> **About the name:** it is **Rus**t + Tube — "Rus" is for the Rust language and has nothing to do
> with Russia. The author is from Ukraine. Слава Україні!

**YouTube should be ashamed that they can't ship a lightweight app themselves.**
Their "desktop app" is a browser tab that eats about half a gigabyte of RAM to play a song.
This is a real native window: no browser engine, no Electron, one half-megabyte binary.

<p align="center"><img src="assets/screenshot.png" alt="Screenshot" width="360"></p>

| | YouTube Music in a browser | RusTube Music |
|---|---|---|
| Memory | ~500 MB | ~30 MB |
| Size | a whole browser | 0.5 MB binary (1.4 MB app with the icon) |
| Engine | Chromium / WebKit | AppKit + AVPlayer |

Measured on the author's Mac (Apple Silicon, macOS 26). Your numbers will differ a little.

## Features

- **Home, search, your library** — playlists, liked songs, albums, artists
- **Plays like the real thing** — whole playlists and albums in order; a single track starts a radio of similar music
- **Instant start** — a track begins playing right away and is swapped to the full file without a gap
- **Offline** — save a playlist, an album or a single track to disk and play it with no network
- **Now Playing page** — big cover, title and what's up next
- **Lyrics in time with the music** — shown in place of the cover on the Now Playing page: the line being
  sung is highlighted and kept in the middle, and clicking a line jumps to it. Songs without timings
  get the plain text
- **Swipe to skip** — a two-finger swipe left or right over the Now Playing page or the bottom panel
  goes to the next or previous track
- **Audio quality switch** — 128 kbps AAC, 256 kbps AAC (YouTube Music Premium, signed in),
  or 48 kbps to save data
- **10-band equalizer** with presets, applied to the actual audio
- **Its own shuffle** — a fair random order over the *whole* playlist that spreads each artist evenly
  and pushes what you heard recently to the back
- **Repeat** (queue or one track), **likes**, queue view
- **Liquid Glass** floating panels on macOS 26, translucent blurred window
- **The cover colours the whole window** — a soft wash of the artwork's colours sits behind the glass
- **Media keys** and the system Now Playing widget
- **Sign-in is optional** — search and playback work without an account
- English and Russian interface (follows the system language, switchable in the app menu)

## Install

You need macOS 11 or newer, [Rust](https://rustup.rs) and `yt-dlp`.

```sh
brew install yt-dlp
git clone https://github.com/aufkm/rustube-music.git
cd rustube-music
./build.sh install
```

`./build.sh install` builds the app and copies it to `/Applications`, where every user of the Mac can run it.
`./build.sh` alone only builds `dist/RusTube Music.app`.

The app is not notarized. If macOS refuses to open a copy you downloaded rather than built,
right-click it and choose Open.

## Using it

- Type in the search field and press Enter. Double-click a track to play it.
- Open **Library** and sign in with Google to get your playlists, likes and personal recommendations.
- Double-clicking a track also opens its big Now Playing page; the back arrow returns to the list.
- The slider icon in the bottom-left corner opens the equalizer; a click anywhere outside it, its ✕ or Esc closes it.
- **Offline:** open a playlist or album and double-click "Save for offline" at the top, or right-click
  any track / playlist and choose "Download for offline". Saved music appears under **Library → Offline**
  and plays without a connection. Single tracks go to "Downloaded songs".

| Key | Action |
|---|---|
| Space (or ⌘P) | Play / pause |
| ⌘→ / ⌘← (or ⌘N / ⌘B) | Next / previous |
| ⌘S | Shuffle |
| ⌘R | Repeat: off → queue → one track |
| ⌘E | Equalizer |
| ⌘L | Like |
| ⌘I | Now Playing page |
| ⌘T | Lyrics |
| ⌘D | Download the current track for offline |
| ⇧⌘D | Download the open playlist or album for offline |
| ⌘[ | Back |
| ⌘F | Search |

## Full transparency: what the app does with your data

It is a small codebase, so you can check every claim below in the source.

**Network.** The app talks to exactly these hosts:

| Host | Why | Carries your account? |
|---|---|---|
| `music.youtube.com` | search, home feed, library, likes | yes, if you signed in |
| `www.youtube.com` | resolving the start of a track | no |
| `*.googlevideo.com` | audio data | no |
| `lh3.googleusercontent.com`, `i.ytimg.com` | cover art | no |
| `accounts.google.com` | only in the sign-in window | you type your credentials into Google's own page |

There is no telemetry, no analytics, no update checks and no server of ours.

**Your session.** After you sign in, the YouTube cookies are stored in
`~/Library/Application Support/RusTube Music/session`:

- readable only by your macOS user (mode `0600`, folder `0700`);
- not encrypted — treat it like a browser profile, and don't copy it to places you don't trust;
- attached only to requests to `music.youtube.com` over HTTPS (see `innertube()` in `src/api.rs`);
- never passed on a command line, never written to logs;
- deleted by **Sign out** in the app menu.

Your password never reaches the app: you enter it on Google's page inside a system web view
whose storage lives in memory and is destroyed when the window closes.

**Files.** To play a track the app downloads it to a temporary folder
(`$TMPDIR/rustube-music-<pid>`), at most ten at a time; the folder is wiped on the next launch.
Music you explicitly save for offline goes to
`~/Library/Application Support/RusTube Music/offline` (audio files, covers and an `index.json`)
and stays there until you remove the offline copy in the app. A track is roughly 1 MB per minute.
Settings (volume, equalizer, shuffle, repeat, language) are in the standard macOS preferences
under `dev.rustube.music`.

## How it works

Short version: AppKit through the raw Objective-C runtime, YouTube Music's own web API for data,
`yt-dlp` for audio, the system `AVPlayer` for playback, and a custom audio tap for the equalizer.
The long version is in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Troubleshooting

- **Tracks don't start / "Could not get the track"** — YouTube changed something. Run `brew upgrade yt-dlp`.
- **"yt-dlp not found"** — `brew install yt-dlp`.
- **The library is empty or asks to sign in again** — the session expired: Sign out, then sign in.
- **Google refuses the sign-in window** — it sometimes blocks embedded browsers. Try again later; please open an issue if it persists.

## Android

There is an Android build with the same features: home, search, library, queue, radio, the same shuffle,
lyrics, likes, Google sign-in, a 10-band equalizer and offline downloads. It is written in Kotlin
(Jetpack Compose + Media3) and lives in [`android/`](android/); it needs neither `yt-dlp` nor any YouTube library.

- **Install:** download `RusTube-Music-<version>-android.apk` from the releases page, open it on the phone and
  allow installation from that source. Android 8.0 or newer.
- **Background playback:** music plays in a foreground service. If your phone still stops it, use
  **⋮ → Don't restrict in background…** once.
- **Lyrics** follow the music as on the Mac; tap a line to jump to it.
- **Swipe** the cover or the mini player left or right for the next or previous track.
- **The cover colours the screen:** its colours wash over the background behind translucent panels.
- **Its own volume slider** on the Now Playing screen: turn the music down without touching the phone's volume.
- **Audio quality:** AAC 128 kbps, 48 kbps, or Opus ~160 kbps (instead of the Premium-only 256 kbps of the Mac app).
- **Your session** is kept in the app's private storage and is attached only to requests to `music.youtube.com`.
- **Build it yourself:** `cd android && ./gradlew assembleRelease` (JDK 17+, Android SDK). Without a
  `keystore.properties` file the APK is signed with the debug key.
- Some tracks are only available to signed-in accounts on YouTube's side; the app skips them.

## Limitations

- The Mac app is macOS only; the Android app is a separate build (see below).
- It relies on an unofficial API and on `yt-dlp`, so it can break when YouTube changes things.
- Not there yet: adding tracks to playlists, history, searching for albums and artists.
- Offline copies are for your own listening on this Mac; respect the rights of the artists.

## Contributing

Issues and pull requests are welcome. Start with [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md);
it explains the handful of ideas the code is built on and lists the debug switches.
The mascot crew is drawn by `tools/make_art.swift` — new crabs are welcome too.

<p align="center">
<img src="assets/mascot-1.png" width="120"><img src="assets/mascot-2.png" width="120"><img src="assets/mascot-3.png" width="120"><img src="assets/mascot-4.png" width="120"><img src="assets/mascot-5.png" width="120">
</p>

## Disclaimer

Unofficial project, not affiliated with or endorsed by YouTube or Google.
"YouTube" and "YouTube Music" are trademarks of Google LLC. The crab is an original drawing
inspired by Ferris, the Rust community mascot. For personal use.

## License

[MIT](LICENSE)
