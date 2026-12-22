# Shelf Reader

A private listening room for your Calibre library. Rust powers both a native desktop window and an Axum/Tokio web server; a local ONNX speech service turns book text into audio. The responsive browser player works on phones, tablets and desktops and can be installed as a PWA over HTTPS.

No sample library is shipped. The first screen connects your real Calibre folder or imports a book. No subscription, API key or cloud narration is required. Initial installation downloads open-source packages and voice models; subsequent narration runs locally.

## Start on your fileserver

Install Docker Engine and the Docker Compose plugin. In this project directory:

1. Copy `.env.example` to `.env`.
2. Set `CALIBRE_LIBRARY` to the **absolute host folder containing `metadata.db`**, and set a private `SHELF_PASSWORD` of at least 12 characters. Set `PUID` and `PGID` to a user/group that can read the library. Optionally set your Content Server URL, port and timezone.
3. Run:

   ```sh
   docker compose up -d
   ```

4. Wait for the first model download, then open `http://YOUR-SERVER:8090` and sign in. First startup can take several minutes. Check `docker compose logs -f speech` for download/load progress; exit log viewing with Ctrl+C.

The Calibre volume is mounted **read-only**, and SQLite opens `metadata.db` with `SQLITE_OPEN_READ_ONLY`. Shelf Reader stores its own progress, bookmarks, pronunciation dictionary and generation queue in a separate SQLite database. It never changes your ebooks or Calibre metadata.

The Compose file creates persistent volumes for app data, audio cache and voice models. Both services run as the configured numeric non-root UID/GID, drop Linux capabilities, use a read-only container filesystem and expose health checks. The speech port is private to the Docker network. A valid Calibre library is required; an empty folder is not a Calibre library.

### Configuration

| Value | Meaning |
|---|---|
| `CALIBRE_LIBRARY` | Absolute library folder on the Docker host. Include spaces normally in `.env`. |
| `CALIBRE_SERVER` | Optional exact Content Server origin and path prefix, e.g. `https://books.home`. |
| `SHELF_PASSWORD` | Single shared login password; 12+ characters. There are no user accounts. |
| `PUID`, `PGID` | Numeric identity for both containers; defaults to `1000:1000`. |
| `PORT` | Published web port; default `8090`. |
| `TZ` | Timezone name, default `America/Toronto`. |
| `CACHE_GB` | Audio cache budget in GiB; default `10`, minimum `1`. |
| `TTS_ENGINE` | `kokoro` (default) or `piper`. |
| `TTS_THREADS` | ONNX CPU inference threads; default `4`. |
| `COOKIE_SECURE` | Set `true` behind HTTPS. Default `false` permits initial LAN HTTP setup. |

`PASSWORD_HASH` is also accepted by the executable as an Argon2 password hash instead of `SHELF_PASSWORD`. Sessions use random opaque cookies, expire after 30 days and are stored hashed in app data. Login attempts are rate limited. Changing the password does not invalidate existing device sessions; sign out devices or clear the `sessions` table while the app is stopped if you need to revoke every session.

### HTTPS and installation on a phone

PWA installation on a home-network hostname requires a trusted HTTPS connection. Put Caddy, Traefik or Nginx in front of port 8090. Preserve the original `Host` header. Do not publish the speech service.

Example Caddy configuration for a local hostname:

```caddyfile
shelf.home.arpa {
    tls internal
    reverse_proxy YOUR-SERVER:8090
}
```

Add that hostname to your local DNS and trust Caddy's local CA on each device. Alternatively use your own domain with a DNS challenge and a publicly trusted certificate. Set `COOKIE_SECURE=true`, restart Shelf Reader, and visit the HTTPS URL. Use the browser's **Install app** or **Add to Home Screen** action. The service worker caches the application shell, not private book text or audio; a working connection to your server is required for listening.

## Listen

Browse/search by title, author, series or tag. Covers come directly from Calibre. **Open Calibre link** accepts book-details links only from the configured Content Server origin and path prefix; it extracts the book ID and opens the mounted library copy. It does not fetch arbitrary URLs. Links pointing at another Calibre library database cannot be resolved unless that library is the mounted one.

Open a book, pick an installed voice, preview the current passage, and press play. The first sentence plays as soon as it is generated; the next two are generated ahead in order. Select a sentence in the reader to start there. Chapter navigation and 15/30-second skips use actual audio durations. Voice and speed are remembered per book.

Speed ranges from **0.5× to 3×** and preserves pitch. The browser uses native pitch-preserving playback; it never regenerates speech when speed changes. Sentence highlighting is exact at sentence boundaries because each clip belongs to one sentence. Remaining whole-book time is marked `~` because it is a reading-rate estimate until every clip has a measured duration.

Progress saves every five seconds while playing, when pausing and on page exit. Sign in on another device and open the same book to resume with the same voice, speed, sentence and offset. Use one active playback device at a time; simultaneous playback uses the most recent saved position. Media Session handlers expose play/pause, seek and chapter actions to supported lock screens and headphones.

The bookmark button saves immediately. Add an optional note, or close the note dialog to keep a plain bookmark. Bookmarks store a text anchor and snippet rather than an audio timestamp; voice and pronunciation changes preserve them. Replacing or editing the source ebook can invalidate anchors.

Sleep options are 5/15/30/45/60 minutes, custom minutes, or the current chapter's end. The final ten seconds fade out. **+10 minutes** extends the timer. Timers belong to the current device session; progress and bookmarks sync, while sleep timers intentionally do not move to another device.

## Pronunciations, generation and export

Use **Pronunciations** for global entries or entries scoped to the currently open book. “Speak it as” is a plain spelling approximation, not an IPA field. Preview before saving. Per-book entries override global entries. Replacements happen in a single pass, so one dictionary entry cannot recursively trigger another.

Audio keys include the effective spoken text, voice, engine address, pause duration and pipeline version. Editing a pronunciation changes only the keys for matching passages; unaffected audio is reused. Old versions become eligible for cache eviction. An already playing clip finishes with its original pronunciation.

**Generate whole book** adds a persistent queue entry. Pause, resume or cancel from **Narration queue**. The current sentence may finish before a pause/cancel takes effect. After a restart the worker resumes from its saved cursor; successfully cached clips are reused. On a failed passage the job stops and displays its error rather than skipping ahead.

Cache eviction removes least recently used audio first to remain within the configured budget. Cached PCM uses roughly **173 MB per hour**; allow enough space for the books you want ready in advance. “Complete” means every passage was generated; later cache pressure can evict it. Playback and export regenerate missing clips. Exported M4Bs and temporary export data live in app data and are outside the audio cache budget.

**Export M4B** assembles sentences in order into AAC audio, includes chapter metadata and the Calibre cover when available, and downloads the finished book. It can fill missing cache entries first. Very long exports need free space for raw PCM plus the M4B; the raw staging format has no WAV 4 GiB limit. Keep the request open and allow a long reverse-proxy response timeout. Exports are retained in app data under `exports`; remove old exports when no longer needed. A failed export can leave its staging directory for diagnosis.

## Voices and hardware

Kokoro-82M is the default, loaded through `kokoro-onnx` and ONNX Runtime in a separate Python container. The API exposes only installed voices, with the model's declared American/British English accent and male/female labels. This release deliberately exposes English voices only; it does not claim that other language voices narrate English with a dependable accent.

Set `TTS_ENGINE=piper` for a lighter engine. The first Piper startup downloads Lessac (American English, female) and Alan (British English, male). Additional Piper voices can be installed in the model volume and listed in `piper-voices.json`, with `id`, `name`, `accent` and `gender`. Each ID must have matching `.onnx` and `.onnx.json` files. Select a Piper voice after switching engines; Kokoro voice IDs do not map to Piper voices.

CPU operation requires no GPU. For an NVIDIA GPU with NVIDIA Container Toolkit installed:

```sh
docker compose -f docker-compose.yml -f docker-compose.gpu.yml up -d --build
```

The GPU image pairs CUDA 12.8/cuDNN 9 with ONNX Runtime GPU 1.22, following the [CUDA provider compatibility requirements](https://onnxruntime.ai/docs/execution-providers/CUDA-ExecutionProvider.html). It chooses an available accelerator provider and retains CPU fallback. Inspect `/health` inside the speech container or its startup logs to see the **actual** provider. GPU passthrough cannot be inferred automatically by an ordinary CPU Docker container; the override is required. AMD/Intel GPU acceleration is not packaged in this release; CPU remains supported on those hosts. The engine interface accepts another local service implementing the same HTTP contract.

### Measured CPU generation speed

Measured on **AMD Ryzen 9 9950X, 16 cores / 32 logical CPUs, Windows**, using **4 ONNX threads**, `CPUExecutionProvider`, the full Kokoro v1.0 model and **Emma / British English (`bf_emma`)**:

| Measurement | Result |
|---|---:|
| Generated audio | 24.898 seconds |
| Generation wall time | 5.273 seconds |
| Real-time factor (generation / audio) | 0.2118 |
| Speed relative to real time | 4.72× |

This is a three-passage warm-engine sample; model download, model loading and warm-up are excluded. It is **not** a prediction for your unspecified fileserver CPU, and small sentences have proportionally more overhead. Raw results are in `benchmark-cpu.json`. Measure your server with:

```sh
docker compose exec speech python benchmark.py --output /models/benchmark.json --voice bf_emma
```

## Desktop window

The default Rust executable opens an eframe/egui desktop app with library browsing, local imports, narration, sentence reading, bookmarks, sleep timer, pronunciation editing, generation and M4B export. Build with `cargo build` (or `cargo build --release`) and run `cargo run`. Dependencies are vendored, so the Rust build can run offline. Build outputs are in `target/debug` or `target/release`.

Start the local speech sidecar with:

```sh
docker compose -f docker-compose.desktop.yml up -d
```

In **Settings & connection**, choose the Calibre folder and keep the local speech URL `http://127.0.0.1:8001`. This standalone speech setup binds only to localhost. An imported book is copied into app data; the original file is not changed. Install `ffmpeg` on PATH for desktop pitch-preserving speed changes and export. Install Calibre's `ebook-convert` and Poppler's `pdftotext` on PATH for desktop AZW3/MOBI/PDF support; the main Docker image already includes them.

To use your desktop-hosted library from browsers, enable **Share this library with my browsers**, choose a password and port, save and restart the desktop app. Its embedded Axum server uses the same progress/bookmark database. Open the browser player from Settings, or use the computer's LAN address from another device. Keep Shelf Reader open while listening remotely. Put HTTPS in front of it for PWA installation. Restart after changing the shared server's library, engine or password settings. Local desktop access is protected by your operating-system account; browser access always requires the configured password.

Desktop data defaults to `data`, cache to `cache`, and settings to `settings.json` in the working directory. `APP_DATA`, `AUDIO_CACHE`, `CALIBRE_LIBRARY`, `CALIBRE_SERVER`, `TTS_URL`, `CACHE_GB` and `PORT` override local settings.

For automatic screenshots:

```sh
cargo run -- --screenshot shots/now.png
```

The window draws about 120 frames, writes a PNG and exits. It opens without activation and stays behind other windows on Windows. The screenshot still renders while unfocused.

## Book formats and accuracy limits

EPUB is the preferred format. Chapters follow the OPF spine, not ZIP entry order. Navigation documents, explicit navigation/pagebreak elements, running `header`/`footer` elements and note-reference markers are omitted. Footnotes/endnotes are optional where the EPUB marks them semantically. Duplicate sentences in the original remain duplicate **text positions** and are read once at each position; they are never globally deduplicated. Paragraph, scene-break and chapter pauses are retained separately from sentence boundaries. Malformed EPUB XHTML produces a repair message rather than silently losing text.

AZW3/MOBI uses Calibre conversion, then the same EPUB pipeline. Text-based PDFs use Poppler. PDF page numbering and repeated edge headers are removed heuristically, and the reader displays a warning. Scanned/image-only PDFs produce an OCR-required message. Multi-column PDFs, complex tables and unmarked footnotes cannot be extracted with guaranteed reading order; inspect the extracted text. DRM-protected EPUBs are rejected; font obfuscation is permitted because it does not encrypt story text. Conversion failures explicitly mention protection or damage. **No DRM removal is implemented.**

Numbers, currency, ISO/named-month dates, common title abbreviations, initials, percentages, clock times and contextual Roman chapter numbers are normalized deterministically. Ambiguous abbreviations (`St.`, for example), slash-form dates, unusual notation and names may need a pronunciation entry. There is no language model rewriting book content.

The automated tests establish extraction/dispatch order and cache behavior. They do **not** prove that a neural voice acoustically says every word correctly. Kokoro/Piper can still mispronounce or occasionally render a word poorly; preview and dictionary controls are provided, but zero acoustic omissions or inventions cannot honestly be guaranteed for arbitrary books. This version does not perform speech-recognition verification or forced alignment.

## Tests and verification

```sh
cargo test --offline
cargo build --no-default-features --offline
python -m unittest discover -s speech -v
node --check web/app.js
node --test tests/player-state.test.cjs
```

Tests use generated EPUB/Calibre fixtures in `checks`, not a fake user library. Coverage includes sentence boundaries, spine order, repeated sentences, optional notes, dates/numbers/abbreviations, trusted Calibre origins, untouched library bytes, selective pronunciation regeneration, queue pause/restart/resume, password sessions, cross-device progress and M4B chapter export (requires ffmpeg/ffprobe). A recording speech backend is used in deterministic Rust tests; the separate CPU benchmark uses the real Kokoro model.

The Windows desktop build, screenshot, Rust/Python tests, real Kokoro CPU inference and ffmpeg chapter export were exercised. Craft Anything's build/screenshot check passed. **Docker startup could not be exercised here because the Docker daemon and Compose plugin were unavailable.** Your actual Calibre library, NVIDIA runtime, PDF/conversion tools in the container and phone lock-screen/PWA behavior remain deployment checks. No existing app was supplied for a visual comparison.

## Updating and backup

Before updating, stop the app briefly and back up its data volume. On a POSIX shell:

```sh
docker compose stop shelf-reader
docker compose run --rm -T --no-deps --entrypoint tar shelf-reader -C /data -czf - . > shelf-reader-data.tgz
docker compose start shelf-reader
```

Keep `.env` and your separate Calibre backup. App data contains listening progress, bookmarks, dictionary entries, job cursors, imported books, conversions and exports. Voice models and cached audio can be regenerated, so backing them up is optional. Stop the app before restoring a backup to avoid mismatched SQLite/WAL files. Restore into an empty app-data volume using the same UID/GID:

```sh
docker compose stop shelf-reader
docker compose run --rm -T --no-deps --entrypoint tar shelf-reader -C /data -xzf - < shelf-reader-data.tgz
docker compose start shelf-reader
```

For desktop backup, close Shelf Reader, then copy `data` and `settings.json`. Preserve file ownership when restoring to a different server. Backups contain session records; protect them like your password.

After replacing the app source with an updated version:

```sh
docker compose build --pull
docker compose up -d
```

Named volumes survive container replacement. Do not use `docker compose down -v` unless you intend to erase app data, cached audio and model downloads. A voice model replacement at the same engine address may require clearing the audio cache; pipeline releases bump the cache version when normalization changes.

## Architecture and source references

`src/library.rs` reads Calibre; `src/text.rs` extracts ordered text; `src/narration.rs` implements the swappable `Engine` trait, cache, jobs and export; `src/store.rs` manages app SQLite; `src/server.rs` serves the API/PWA; `src/desktop.rs` provides the native window. The frontend uses browser APIs and has no CDN dependencies. `speech/service.py` implements `GET /health`, `GET /voices` and `POST /synthesize`, returning 24 kHz mono PCM WAV. The engine URL is administrator configuration, never a book-provided URL.

Implementation references: [Kokoro ONNX](https://github.com/thewh1teagle/kokoro-onnx), [Kokoro voice metadata](https://huggingface.co/hexgrad/Kokoro-82M/blob/main/VOICES.md), [Piper Python API](https://github.com/OHF-Voice/piper1-gpl/blob/main/docs/API_PYTHON.md). See `THIRD_PARTY.md` for dependency and model licenses.
