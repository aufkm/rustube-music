# Architecture

RusTube Music is about 3,800 lines of Rust in six files. There is no GUI framework,
no async runtime and no Objective-C bindings crate. The only dependency is `serde_json`.

```
src/
  main.rs   window, lists, playback logic, queue, shuffle, all UI callbacks
  api.rs    YouTube Music API client, session, track download
  eq.rs     10-band equalizer running inside the system audio pipeline
  offline.rs  playlists saved to disk for offline listening
  login.rs  Google sign-in window
  objc.rs   small glue layer over the Objective-C runtime + in-process HTTP
tools/
  make_art.swift   draws the icon and the mascots (run only when changing the art)
```

## Talking to macOS without bindings (`objc.rs`)

Everything goes through one macro that casts `objc_msgSend` to a typed function pointer:

```rust
let window = msg![Id; cls(c"NSWindow"), c"alloc"];
msg![(); window, c"setTitle:", ns("RusTube Music") => Id];
```

One Objective-C class (`RTMDelegate`) is created at runtime and receives every callback:
table data source, button actions, timers, media keys, sign-in navigation.
This keeps the binary under half a megabyte, at the price of no compile-time checks on
selectors and argument types — a wrong type is a crash, not a compiler error.

## Data (`api.rs`)

The app speaks "InnerTube", the internal JSON API of music.youtube.com, as the `WEB_REMIX` client.

- Responses are huge and their layout changes often, so nothing is parsed by fixed paths.
  `walk()` goes through the JSON in document order and turns it into a flat list of rows:
  header, track, link (playlist / album / artist). The same function renders the home feed,
  the library, playlists, albums and artist pages.
- Long playlists arrive in pages. The first page is shown immediately, the rest is appended
  in the background.
- HTTP runs in-process through Foundation, so connections are reused. Cookies handling and the
  on-disk response cache are switched off.

## Playback

YouTube does not hand out a plain, complete audio URL to an anonymous client, so playback has
two stages:

1. **Instant start.** The iOS client API returns a direct URL from which YouTube serves only the
   first megabyte (about a minute of audio). The app downloads that megabyte in ~0.3 s and starts
   playing it from a temporary file.
2. **Full track.** In parallel `yt-dlp` downloads the whole track (AAC, itag 140) to a temporary
   file. This takes several seconds.
3. **Seamless handover.** A second, standby `AVPlayer` opens the full file, pauses a couple of
   seconds ahead of the current position, and starts exactly when the active player reaches that
   point. The two players then swap roles.

The next track in the queue is downloaded in advance, so moving on is instant.
Only the last ten tracks are kept on disk; the folder is wiped on every launch.

Playing local files instead of a network stream is what makes the equalizer possible:
`AVPlayer` does not allow audio processing on HLS streams.

One catch: for this file format `AVPlayer` reports twice the real duration, which would add
a tail of silence after every song. The exact duration therefore comes from `yt-dlp` and the
app ends the track by its own clock.

## Offline (`offline.rs`)

Saving a playlist writes its track list to `index.json` and downloads the missing files with
three worker threads into `~/Library/Application Support/RusTube Music/offline`.
Playback checks this folder first, so a saved track plays instantly and without a network.
Removing a list drops it from the index and sweeps every file the index no longer references.

## Equalizer (`eq.rs`)

An `MTAudioProcessingTap` is attached to every player item. Its callback receives 32-bit float
PCM and runs ten peaking biquad filters per channel (coefficients from the RBJ "Audio EQ Cookbook").
Gains live in atomics; the audio thread recomputes coefficients when a version counter changes.
A pre-gain proportional to the largest boost prevents clipping.

## Shuffle

Not the playlist order YouTube returns (`shuffle_tracks` in `main.rs`, covered by a unit test):

1. A Fisher–Yates permutation driven by the system generator (`arc4random_uniform`).
2. Each artist's tracks are placed evenly along the queue with a random phase and a little jitter,
   so one artist never comes in a clump.
3. Tracks played recently (the last 300 are remembered for the session) go to the back.
4. Any same-artist neighbours that remain are moved apart.

Long playlists load in pages of 100; pages that arrive after playback started are mixed into the
unplayed part of the queue, so the shuffle covers the whole playlist. With repeat on, every new
round gets a new order. Turning shuffle off restores the original order around the current track.

## Quick start handover

The first megabyte plays on one `AVPlayer` while the full file downloads. The second player is then
started with `setRate:time:atHostTime:` so that it is at the same position at the same host-clock
instant, and the first one is dropped at that instant — no gap and no repeated fragment.

## Audio quality

128 kbps (itag 140) is the default and needs no account. 48 kbps (itag 139) saves data.
256 kbps (itag 141) is served only to signed-in Premium subscribers, so in this mode — and only in
this mode — the session is handed to `yt-dlp`: as a cookie file with mode 0600 inside the app's
0700 support directory, created per download and removed right after it. Only the file path is on
the command line. If that download fails, the track is fetched at 128 kbps without the session.
The mode is opt-in (Playback menu); be aware that Google may limit accounts that download heavily.

## Lyrics

`next` returns a lyrics tab id (`MPLY…`). Loaded on demand, once per track, in this order:

1. `browse` on that id as the `ANDROID_MUSIC` client (no session attached): the mobile app is the only
   client that gets a start time for every line. Official audio tracks usually have them, music videos
   do not.
2. Otherwise [LRCLIB](https://lrclib.net), an open lyrics database, is searched by title and artist, and
   a record is accepted only if its duration is within two seconds of the track — a video and the album
   cut have different timings. Only the title and the artist are sent there, never the session.
3. Otherwise the plain text: from the mobile response, from `browse` as the website, or from LRCLIB.

With timings the text view is driven by a 0.1 s timer: the current line is recoloured in the text
storage and the clip view is animated so that the line sits in the middle. Every line is a link whose
value is its index, so a click seeks to it. After a manual scroll the view stays put for three seconds.

## Swipe

`RTMWindow` overrides `sendEvent:` and watches trackpad scroll events that begin over the Now Playing page
or the bottom panel. Once a gesture is clearly horizontal it is taken away from the views under the
cursor, and 50 points of travel skip one track — left for next, right for previous, following the
fingers whichever scroll direction is set in System Settings.

## Cover-coloured background

The current cover is drawn into a 5-point image and stretched over the whole window as the contents of
a half-transparent layer under everything else. Scaling so few pixels up gives a smooth wash of the
cover's colours with no blur filter, and the blurred desktop still shows through it.

## Sign-in (`login.rs`)

A `WKWebView` with an in-memory data store shows the regular Google sign-in page. When the page
lands on music.youtube.com, the app reads the cookies for `youtube.com`, saves them and closes the
window. WebKit is `dlopen`-ed only for this window, so it costs nothing in normal use.

Every API request is then signed the way the website does it:
`Authorization: SAPISIDHASH <time>_<sha1(time + " " + SAPISID + " " + origin)>`.

## Threads and state

- The main thread owns every AppKit object.
- Network calls, `yt-dlp` and image decoding run on plain `std::thread`s.
- All shared state is one `Mutex<State>`. The lock is never held across an AppKit call, because
  AppKit can call back into the data source synchronously.
- Background threads never touch the UI; they change the state and ask the main thread to refresh
  with `performSelectorOnMainThread`.

## Debug switches

Environment variables, useful when hacking on the player:

| Variable | Effect |
|---|---|
| `YTM_DEBUG=1` | log playback events to stderr |
| `YTM_TEST="query"` | search and play the first result on launch |
| `YTM_MUTE=1` | start with volume 0 |
| `YTM_TAB=0..3` | open a given tab on launch |
| `YTM_OPEN=<browseId>` | open a page on launch |
| `YTM_EQ=1` | show the equalizer panel on launch |
| `YTM_NOQUICK=1` | disable instant start |
| `YTM_LOGIN=1` | show the sign-in window on launch |
