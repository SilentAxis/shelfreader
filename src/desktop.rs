use crate::{
    library::{self, Book},
    narration::{Clip, Narrator, Voice},
    store::{Bookmark, Config, Progress, Pronunciation, Store},
    text::{self, Document},
};
use eframe::egui::{self, Color32, FontId, Pos2, Rect, RichText, Stroke, Vec2};
use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver, Sender},
    time::{Duration, Instant},
};

const BG: Color32 = Color32::from_rgb(250, 248, 243);
const SIDE: Color32 = Color32::from_rgb(240, 237, 229);
const INK: Color32 = Color32::from_rgb(48, 46, 43);
const MUTED: Color32 = Color32::from_rgb(137, 133, 123);
const LINE: Color32 = Color32::from_rgb(229, 224, 213);
const WINE: Color32 = Color32::from_rgb(117, 70, 63);
const TINT: Color32 = Color32::from_rgb(236, 225, 218);

enum Message {
    Books(anyhow::Result<Vec<Book>>),
    Cover(i64, egui::ColorImage),
    Opened(anyhow::Result<(Book, Document, Progress)>),
    Voices(anyhow::Result<Vec<Voice>>),
    Audio(u64, anyhow::Result<(Clip, Vec<u8>)>),
    Seek(u64, anyhow::Result<(usize, f64)>),
    Notice(String),
    Export(anyhow::Result<PathBuf>),
}
struct Player {
    _stream: rodio::OutputStream,
    handle: rodio::OutputStreamHandle,
    sink: Option<rodio::Sink>,
    start: f64,
    duration: f64,
    preview: bool,
}
pub struct Desktop {
    config: Config,
    store: Store,
    narrator: Narrator,
    books: Vec<Book>,
    page: String,
    query: String,
    filter: usize,
    tx: Sender<Message>,
    rx: Receiver<Message>,
    notice: String,
    busy: bool,
    book: Option<Book>,
    doc: Option<Document>,
    progress: Progress,
    voices: Vec<Voice>,
    player: Option<Player>,
    generation: u64,
    loading: bool,
    settings: bool,
    link_dialog: bool,
    link: String,
    sleep_dialog: bool,
    sleep: Option<Instant>,
    sleep_end: bool,
    custom_minutes: u32,
    dict_word: String,
    dict_spoken: String,
    dict_scope: bool,
    dict_edit: String,
    bookmark_edit: Option<Bookmark>,
    last_save: Instant,
    last_saved: Option<(i64, String)>,
    shots: Option<PathBuf>,
    frames: u32,
    screenshot_requested: bool,
    cover_textures: std::collections::HashMap<i64, egui::TextureHandle>,
    sort: usize,
    cover_tx: Sender<(i64, PathBuf)>,
    cover_pending: std::collections::HashSet<i64>,
    books_gen: u64,
    saves: u64,
    view: Vec<usize>,
    view_key: String,
    password: String,
    browser_running: bool,
    worker_version: std::sync::Arc<std::sync::atomic::AtomicU64>,
}
pub fn run(args: Vec<String>) -> anyhow::Result<()> {
    let screenshot = args
        .iter()
        .position(|s| s == "--screenshot")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from);
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1320.0, 900.0])
        .with_min_inner_size([1000.0, 680.0])
        .with_title("Shelf Reader");
    if screenshot.is_some() {
        viewport = viewport.with_active(false);
        #[cfg(target_os = "windows")]
        {
            viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }
    #[allow(unused_mut)]
    let mut options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    #[cfg(target_os = "macos")]
    if screenshot.is_some() {
        options.event_loop_builder = Some(Box::new(|builder| {
            use winit::platform::macos::EventLoopBuilderExtMacOS;
            builder.with_activate_ignoring_other_apps(false);
        }));
    }
    eframe::run_native(
        "Shelf Reader",
        options,
        Box::new(move |cc| Ok(Box::new(Desktop::new(cc, screenshot)?))),
    )
    .map_err(|e| anyhow::anyhow!(e.to_string()))
}
fn label(ui: &mut egui::Ui, text: impl Into<String>, size: f32, color: Color32) {
    ui.label(RichText::new(text).size(size).color(color));
}
fn heading(ui: &mut egui::Ui, text: impl Into<String>, size: f32) {
    ui.label(
        RichText::new(text)
            .font(FontId::new(size, egui::FontFamily::Name("serif".into())))
            .color(INK),
    );
}
fn primary(ui: &mut egui::Ui, text: &str) -> bool {
    ui.add(
        egui::Button::new(RichText::new(text).size(13.0).color(Color32::WHITE))
            .fill(WINE)
            .stroke(Stroke::NONE)
            .rounding(6.0)
            .min_size(Vec2::new(140.0, 39.0)),
    )
    .clicked()
}
fn line(ui: &mut egui::Ui) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter()
        .line_segment([r.left_top(), r.right_top()], Stroke::new(1.0_f32, LINE));
}
fn book_icon(p: &egui::Painter, r: Rect, color: Color32) {
    let mid = r.center().x;
    let y = r.top();
    let bottom = r.bottom();
    let left = r.left();
    let right = r.right();
    let pts = vec![
        Pos2::new(left, y + 3.0),
        Pos2::new(left + 8.0, y),
        Pos2::new(mid, y + 6.0),
        Pos2::new(right - 8.0, y),
        Pos2::new(right, y + 3.0),
        Pos2::new(right, bottom - 4.0),
        Pos2::new(right - 8.0, bottom - 7.0),
        Pos2::new(mid, bottom),
        Pos2::new(left + 8.0, bottom - 7.0),
        Pos2::new(left, bottom - 4.0),
        Pos2::new(left, y + 3.0),
    ];
    p.add(egui::Shape::line(pts, Stroke::new(1.7_f32, color)));
    p.line_segment(
        [Pos2::new(mid, y + 6.0), Pos2::new(mid, bottom)],
        Stroke::new(1.3_f32, color),
    );
}
impl Desktop {
    fn new(cc: &eframe::CreationContext<'_>, shots: Option<PathBuf>) -> anyhow::Result<Self> {
        let mut fonts = egui::FontDefinitions::default();
        let serif = std::fs::read("C:/Windows/Fonts/georgia.ttf").ok();
        if let Some(bytes) = serif {
            fonts
                .font_data
                .insert("shelf-serif".into(), egui::FontData::from_owned(bytes));
            fonts.families.insert(
                egui::FontFamily::Name("serif".into()),
                vec!["shelf-serif".into()],
            );
        } else {
            fonts.families.insert(
                egui::FontFamily::Name("serif".into()),
                fonts.families[&egui::FontFamily::Proportional].clone(),
            );
        }
        if let Ok(bytes) = std::fs::read("C:/Windows/Fonts/seguisym.ttf") {
            fonts
                .font_data
                .insert("symbols".into(), egui::FontData::from_owned(bytes));
            fonts
                .families
                .get_mut(&egui::FontFamily::Proportional)
                .unwrap()
                .push("symbols".into());
            fonts
                .families
                .get_mut(&egui::FontFamily::Name("serif".into()))
                .unwrap()
                .push("symbols".into());
        }
        cc.egui_ctx.set_fonts(fonts);
        let mut style = (*cc.egui_ctx.style()).clone();
        style.visuals = egui::Visuals::light();
        style.visuals.panel_fill = BG;
        style.visuals.window_fill = BG;
        style.visuals.override_text_color = Some(INK);
        style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, LINE);
        style.visuals.widgets.inactive.bg_fill = Color32::from_rgb(255, 252, 247);
        style.visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(255, 252, 247);
        style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, LINE);
        style.visuals.widgets.hovered.weak_bg_fill = TINT;
        style.visuals.selection.bg_fill = TINT;
        style.visuals.selection.stroke = Stroke::new(1.0_f32, WINE);
        style.spacing.button_padding = Vec2::new(13.0, 9.0);
        style.spacing.item_spacing = Vec2::new(10.0, 8.0);
        cc.egui_ctx.set_style(style);
        let config = Config::load();
        let store = Store::open(&config)?;
        let narrator = Narrator::new(config.clone(), store.clone());
        let (tx, rx) = mpsc::channel();
        let player = rodio::OutputStream::try_default()
            .ok()
            .map(|(stream, handle)| Player {
                _stream: stream,
                handle,
                sink: None,
                start: 0.0,
                duration: 0.0,
                preview: false,
            });
        // Covers are decoded on background threads so a big library never freezes the window.
        let (cover_tx, cover_rx) = mpsc::channel::<(i64, PathBuf)>();
        let cover_rx = std::sync::Arc::new(std::sync::Mutex::new(cover_rx));
        for _ in 0..3 {
            let (rx, out) = (cover_rx.clone(), tx.clone());
            std::thread::spawn(move || loop {
                let job = rx.lock().ok().and_then(|r| r.recv().ok());
                let Some((id, path)) = job else { break };
                if let Ok(im) = image::open(&path) {
                    let im = im.thumbnail(220, 320).into_rgba8();
                    let size = [im.width() as usize, im.height() as usize];
                    let image = egui::ColorImage::from_rgba_unmultiplied(size, im.as_raw());
                    if out.send(Message::Cover(id, image)).is_err() {
                        break;
                    }
                }
            });
        }
        let mut app = Self {
            config,
            store,
            narrator,
            books: vec![],
            page: "Library".into(),
            query: String::new(),
            filter: 0,
            tx,
            rx,
            notice: String::new(),
            busy: false,
            book: None,
            doc: None,
            progress: Progress::default(),
            voices: vec![],
            player,
            generation: 0,
            loading: false,
            settings: false,
            link_dialog: false,
            link: String::new(),
            sleep_dialog: false,
            sleep: None,
            sleep_end: false,
            custom_minutes: 20,
            dict_word: String::new(),
            dict_spoken: String::new(),
            dict_scope: false,
            dict_edit: String::new(),
            bookmark_edit: None,
            last_save: Instant::now(),
            last_saved: None,
            shots,
            frames: 0,
            screenshot_requested: false,
            cover_textures: Default::default(),
            sort: 0,
            cover_tx,
            cover_pending: Default::default(),
            books_gen: 0,
            saves: 0,
            view: vec![],
            view_key: String::new(),
            password: String::new(),
            browser_running: false,
            worker_version: Default::default(),
        };
        app.reload();
        if app.shots.is_none() {
            app.load_voices();
            if app.config.share_browser && !app.config.password_hash.is_empty() {
                let (c, store, n, hash, tx) = (
                    app.config.clone(),
                    app.store.clone(),
                    app.narrator.clone(),
                    app.config.password_hash.clone(),
                    app.tx.clone(),
                );
                app.browser_running = true;
                std::thread::spawn(move || {
                    let result = tokio::runtime::Runtime::new()
                        .map_err(anyhow::Error::from)
                        .and_then(|rt| rt.block_on(crate::server::serve(c, store, n, hash)));
                    if let Err(e) = result {
                        let _ = tx.send(Message::Notice(format!("Browser server: {e}")));
                    }
                });
            } else {
                app.start_worker();
            }
        }
        Ok(app)
    }
    fn start_worker(&self) {
        use std::sync::atomic::Ordering;
        let version = self.worker_version.fetch_add(1, Ordering::SeqCst) + 1;
        let (n, token) = (self.narrator.clone(), self.worker_version.clone());
        std::thread::spawn(move || {
            while token.load(Ordering::SeqCst) == version {
                let _ = n.work_once();
                std::thread::sleep(Duration::from_millis(500));
            }
        });
    }
    fn reload(&mut self) {
        let (c, s, tx) = (self.config.clone(), self.store.clone(), self.tx.clone());
        self.busy = true;
        std::thread::spawn(move || {
            let _ = tx.send(Message::Books(library::books(&c, &s)));
        });
    }
    fn load_voices(&self) {
        let (n, tx) = (self.narrator.clone(), self.tx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Message::Voices(n.engine.voices()));
        });
    }
    fn open(&mut self, id: i64) {
        self.save();
        self.stop();
        let (c, s, tx) = (self.config.clone(), self.store.clone(), self.tx.clone());
        self.busy = true;
        std::thread::spawn(move || {
            let r = (|| {
                let b = library::book(&c, &s, id)?;
                let mut p = s.progress(id);
                let d = text::load(&c, &b, p.footnotes)?;
                p.sentence = p.sentence.min(d.sentences.len() - 1);
                Ok((b, d, p))
            })();
            let _ = tx.send(Message::Opened(r));
        });
    }
    fn stop(&mut self) {
        self.generation += 1;
        self.loading = false;
        if let Some(p) = &mut self.player {
            if let Some(s) = p.sink.take() {
                s.stop();
            }
        }
    }
    fn paused(&self) -> bool {
        self.player
            .as_ref()
            .and_then(|p| p.sink.as_ref())
            .map(|s| s.is_paused())
            .unwrap_or(true)
    }
    fn offset(&self) -> f64 {
        self.player
            .as_ref()
            .filter(|p| !p.preview)
            .and_then(|p| {
                p.sink
                    .as_ref()
                    .map(|s| p.start + s.get_pos().as_secs_f64() * self.progress.speed as f64)
            })
            .unwrap_or(self.progress.offset)
    }
    fn save(&mut self) {
        if let Some(b) = &self.book {
            self.progress.offset = self.offset();
            let key = progress_key(&self.progress);
            if self.last_saved.as_ref() != Some(&(b.id, key.clone())) {
                match self.store.save_progress(b.id, &self.progress) {
                    Ok(_) => {
                        self.last_saved = Some((b.id, key));
                        self.saves += 1;
                    }
                    Err(e) => self.notice = e.to_string(),
                }
            }
        }
        self.last_save = Instant::now();
    }
    fn play(&mut self, index: usize, offset: f64) {
        let Some(doc) = &self.doc else { return };
        if index >= doc.sentences.len() {
            return;
        }
        let sentence = doc.sentences[index].clone();
        self.stop();
        if let Some(p) = &mut self.player {
            p.preview = false;
        }
        self.progress.sentence = index;
        self.progress.offset = offset;
        self.loading = true;
        let (n, tx, gen, voice, speed, book) = (
            self.narrator.clone(),
            self.tx.clone(),
            self.generation,
            self.progress.voice.clone(),
            self.progress.speed,
            self.book.as_ref().unwrap().id,
        );
        std::thread::spawn(move || {
            let r = (|| -> anyhow::Result<(Clip, Vec<u8>)> {
                let clip = n.clip(&sentence, &voice, &n.store.dictionary(book)?)?;
                let bytes = if (speed - 1.0).abs() < 0.001 {
                    std::fs::read(&clip.path)?
                } else {
                    let temp = n
                        .config
                        .cache
                        .join(format!("play-{}.wav", uuid::Uuid::new_v4()));
                    let filter = if speed > 2.0 {
                        format!("atempo=2,atempo={}", speed / 2.0)
                    } else {
                        format!("atempo={speed}")
                    };
                    let result=std::process::Command::new("ffmpeg").args(["-hide_banner","-loglevel","error","-y","-i"]).arg(&clip.path).args(["-af",&filter]).arg(&temp).output().map_err(|_|anyhow::anyhow!("Install ffmpeg for pitch-preserving desktop speed control. The browser player needs no extra tool."))?;
                    anyhow::ensure!(
                        result.status.success(),
                        "Speed processing failed: {}",
                        String::from_utf8_lossy(&result.stderr)
                    );
                    let bytes = std::fs::read(&temp)?;
                    let _ = std::fs::remove_file(temp);
                    bytes
                };
                Ok((clip, bytes))
            })();
            let _ = tx.send(Message::Audio(gen, r));
        });
    }
    fn toggle(&mut self) {
        if self.loading {
            self.stop();
            return;
        }
        if self.paused() {
            if let Some(book) = &self.book {
                let id = book.id;
                let remote = self.store.progress(id);
                if self.last_saved.as_ref() == Some(&(id, progress_key(&self.progress)))
                    && progress_key(&remote) != progress_key(&self.progress)
                {
                    if let Ok(doc) = self.narrator.document(id, remote.footnotes) {
                        self.stop();
                        self.doc = Some((*doc).clone());
                        self.progress = remote;
                        self.progress.sentence =
                            self.progress.sentence.min(doc.sentences.len() - 1);
                        self.last_saved = Some((id, progress_key(&self.progress)));
                        self.play(self.progress.sentence, self.progress.offset);
                        return;
                    }
                }
            }
        }
        if let Some(s) = self.player.as_ref().and_then(|p| p.sink.as_ref()) {
            if s.is_paused() {
                s.play();
            } else {
                s.pause();
                self.save();
            }
        } else {
            self.play(self.progress.sentence, self.progress.offset);
        }
    }
    fn skip(&mut self, seconds: f64) {
        let Some(doc) = &self.doc else { return };
        let total = doc.sentences.len();
        let mut index = self.progress.sentence;
        let mut offset = self.offset() + seconds;
        self.stop();
        self.loading = true;
        let (n, tx, gen, book, voice, footnotes) = (
            self.narrator.clone(),
            self.tx.clone(),
            self.generation,
            self.book.as_ref().unwrap().id,
            self.progress.voice.clone(),
            self.progress.footnotes,
        );
        std::thread::spawn(move || {
            let result = (|| -> anyhow::Result<(usize, f64)> {
                while offset < 0.0 && index > 0 {
                    index -= 1;
                    offset += n.book_clip(book, index, &voice, footnotes)?.duration;
                }
                while index + 1 < total {
                    let duration = n.book_clip(book, index, &voice, footnotes)?.duration;
                    if offset < duration {
                        break;
                    }
                    offset -= duration;
                    index += 1;
                }
                let duration = n.book_clip(book, index, &voice, footnotes)?.duration;
                Ok((index, offset.clamp(0.0, (duration - 0.01).max(0.0))))
            })();
            let _ = tx.send(Message::Seek(gen, result));
        });
    }
    fn preview(&mut self, spoken: String) {
        self.save();
        self.stop();
        self.loading = true;
        let (n, tx, voice, book, gen) = (
            self.narrator.clone(),
            self.tx.clone(),
            self.progress.voice.clone(),
            self.book.as_ref().map(|b| b.id).unwrap_or(0),
            self.generation,
        );
        if let Some(p) = &mut self.player {
            p.preview = true;
        }
        std::thread::spawn(move || {
            let r = (|| {
                let clip = n.preview(&spoken, &voice, book)?;
                let bytes = std::fs::read(&clip.path)?;
                Ok((clip, bytes))
            })();
            let _ = tx.send(Message::Audio(gen, r));
        });
    }
    fn messages(&mut self, ctx: &egui::Context) {
        while let Ok(message) = self.rx.try_recv() {
            match message {
                Message::Books(result) => {
                    self.busy = false;
                    match result {
                        Ok(b) => {
                            self.books = b;
                            self.cover_textures.clear();
                            self.cover_pending.clear();
                            self.books_gen += 1;
                        }
                        Err(e) => self.notice = e.to_string(),
                    }
                }
                Message::Cover(id, image) => {
                    if self.cover_pending.contains(&id) {
                        self.cover_textures.insert(
                            id,
                            ctx.load_texture(
                                format!("cover{id}"),
                                image,
                                egui::TextureOptions::LINEAR,
                            ),
                        );
                    }
                }
                Message::Opened(r) => {
                    self.busy = false;
                    match r {
                        Ok((b, d, p)) => {
                            self.last_saved = Some((b.id, progress_key(&p)));
                            self.book = Some(b);
                            self.doc = Some(d);
                            self.progress = p;
                            self.page = "Now listening".into();
                            self.notice.clear();
                        }
                        Err(e) => self.notice = e.to_string(),
                    }
                }
                Message::Voices(r) => match r {
                    Ok(v) => {
                        self.voices = v;
                    }
                    Err(e) => self.notice = e.to_string(),
                },
                Message::Audio(gen, result) => {
                    if gen != self.generation {
                        continue;
                    }
                    self.loading = false;
                    match result {
                        Ok((clip, bytes)) => {
                            if let Some(p) = &mut self.player {
                                match rodio::Decoder::new(std::io::Cursor::new(bytes)) {
                                    Ok(source) => {
                                        match rodio::Sink::try_new(&p.handle) {
                                            Ok(sink) => {
                                                sink.append(source);
                                                p.duration = clip.duration;
                                                p.start = 0.0;
                                                if !p.preview {
                                                    let _ = sink.try_seek(Duration::from_secs_f64(
                                                        self.progress.offset
                                                            / self.progress.speed as f64,
                                                    ));
                                                }
                                                p.sink = Some(sink);
                                                if !p.preview {
                                                    if let Some(doc) = &self.doc {
                                                        let (n, tx, voice, book, start, end) = (
                                                            self.narrator.clone(),
                                                            self.tx.clone(),
                                                            self.progress.voice.clone(),
                                                            self.book.as_ref().unwrap().id,
                                                            self.progress.sentence + 1,
                                                            (self.progress.sentence + 3)
                                                                .min(doc.sentences.len()),
                                                        );
                                                        let doc = doc.clone();
                                                        std::thread::spawn(move || {
                                                            if let Ok(entries) =
                                                                n.store.dictionary(book)
                                                            {
                                                                for i in start..end {
                                                                    if let Err(e) = n.clip(
                                                                        &doc.sentences[i],
                                                                        &voice,
                                                                        &entries,
                                                                    ) {
                                                                        let _=tx.send(Message::Notice(format!("Generation ahead: {e}")));
                                                                        break;
                                                                    }
                                                                }
                                                            }
                                                        });
                                                    }
                                                }
                                            }
                                            Err(e) => self.notice = e.to_string(),
                                        }
                                    }
                                    Err(e) => self.notice = e.to_string(),
                                }
                            } else {
                                self.notice="No audio output device is available. Connect speakers or headphones.".into();
                            }
                        }
                        Err(e) => self.notice = e.to_string(),
                    }
                }
                Message::Seek(gen, result) => {
                    if gen == self.generation {
                        self.loading = false;
                        match result {
                            Ok((index, offset)) => self.play(index, offset),
                            Err(e) => self.notice = e.to_string(),
                        }
                    }
                }
                Message::Notice(s) => {
                    self.notice = s;
                    self.busy = false;
                }
                Message::Export(r) => {
                    self.busy = false;
                    self.notice = match r {
                        Ok(p) => format!("M4B saved to {}", p.display()),
                        Err(e) => e.to_string(),
                    };
                }
            }
        }
    }
    fn sidebar(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("navigation")
            .exact_width(225.0)
            .resizable(false)
            .frame(
                egui::Frame::none()
                    .fill(SIDE)
                    .inner_margin(egui::Margin::symmetric(21.0, 30.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(36.0), egui::Sense::hover());
                    ui.painter().rect_filled(r, 8.0, WINE);
                    book_icon(
                        ui.painter(),
                        r.shrink(8.0),
                        Color32::from_rgb(248, 240, 227),
                    );
                    ui.vertical(|ui| {
                        heading(ui, "Shelf Reader", 20.0);
                        label(ui, "YOUR LISTENING ROOM", 8.0, MUTED);
                    });
                });
                ui.add_space(40.0);
                label(ui, "YOUR SPACE", 9.0, MUTED);
                ui.add_space(7.0);
                for (icon, name) in [
                    ("▤", "Library"),
                    ("◷", "Continue listening"),
                    ("♧", "Bookmarks"),
                ] {
                    self.nav(ui, icon, name);
                }
                ui.add_space(24.0);
                label(ui, "MAKE IT YOURS", 9.0, MUTED);
                ui.add_space(7.0);
                for (icon, name) in [("≋", "Narration queue"), ("Aa", "Pronunciations")] {
                    self.nav(ui, icon, name);
                }
                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    if ui
                        .add(egui::Button::new("⚙   Settings & connection").frame(false))
                        .clicked()
                    {
                        self.settings = true;
                    }
                    ui.add_space(10.0);
                    label(ui, "Your stories stay on your server.", 10.0, MUTED);
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(7.0), egui::Sense::hover());
                        ui.painter().circle_filled(
                            r.center(),
                            3.0,
                            Color32::from_rgb(93, 116, 102),
                        );
                        label(ui, "LOCAL BY DESIGN", 9.0, MUTED);
                    });
                    ui.add_space(12.0);
                    line(ui);
                });
            });
    }
    fn nav(&mut self, ui: &mut egui::Ui, icon: &str, name: &str) {
        let active = self.page == name;
        let (r, response) = ui.allocate_exact_size(Vec2::new(183.0, 41.0), egui::Sense::click());
        if active || response.hovered() {
            ui.painter().rect_filled(
                r,
                6.0,
                if active {
                    TINT
                } else {
                    Color32::from_rgb(233, 228, 218)
                },
            );
        }
        let color = if active { WINE } else { INK };
        ui.painter().text(
            Pos2::new(r.left() + 12.0, r.center().y),
            egui::Align2::LEFT_CENTER,
            icon,
            FontId::proportional(15.0),
            color,
        );
        ui.painter().text(
            Pos2::new(r.left() + 38.0, r.center().y),
            egui::Align2::LEFT_CENTER,
            name,
            FontId::proportional(12.0),
            color,
        );
        if name == "Library" {
            ui.painter().text(
                Pos2::new(r.right() - 12.0, r.center().y),
                egui::Align2::RIGHT_CENTER,
                self.books.len().to_string(),
                FontId::proportional(11.0),
                color,
            );
        }
        if response.clicked() {
            self.page = name.into();
        }
    }
    fn player_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("player")
            .exact_height(107.0)
            .frame(
                egui::Frame::none()
                    .fill(Color32::from_rgb(255, 252, 247))
                    .stroke(Stroke::new(1.0_f32, LINE))
                    .inner_margin(egui::Margin::symmetric(27.0, 17.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(305.0, 70.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            let (r, _) =
                                ui.allocate_exact_size(Vec2::new(43.0, 58.0), egui::Sense::hover());
                            ui.painter().rect_filled(r, 4.0, SIDE);
                            book_icon(
                                ui.painter(),
                                r.shrink2(Vec2::new(10.0, 16.0)),
                                Color32::from_rgb(170, 160, 142),
                            );
                            ui.add_space(6.0);
                            ui.vertical(|ui| {
                                ui.add_space(12.0);
                                label(
                                    ui,
                                    self.book
                                        .as_ref()
                                        .map(|b| b.title.chars().take(30).collect::<String>())
                                        .unwrap_or_else(|| "A story is waiting for you".into()),
                                    12.0,
                                    INK,
                                );
                                label(
                                    ui,
                                    self.doc
                                        .as_ref()
                                        .map(|d| {
                                            d.chapters[d.sentences[self.progress.sentence].chapter]
                                                .title
                                                .chars()
                                                .take(38)
                                                .collect::<String>()
                                        })
                                        .unwrap_or_else(|| {
                                            "Choose a book from your library to begin".into()
                                        }),
                                    10.0,
                                    MUTED,
                                );
                            });
                        },
                    );
                    let width = (ui.available_width() - 185.0).max(250.0);
                    ui.allocate_ui_with_layout(
                        Vec2::new(width, 70.0),
                        egui::Layout::top_down(egui::Align::Center),
                        |ui| {
                            ui.add_enabled_ui(self.book.is_some(), |ui| {
                                ui.horizontal(|ui| {
                                    ui.add_space(((width - 348.0) / 2.0).max(0.0));
                                    if ui.button("|◀").on_hover_text("Previous chapter").clicked()
                                    {
                                        self.chapter(-1);
                                    }
                                    if ui.small_button("−30").clicked() {
                                        self.skip(-30.0);
                                    }
                                    if ui.small_button("−15").clicked() {
                                        self.skip(-15.0);
                                    }
                                    let symbol = if self.loading {
                                        "…"
                                    } else if self.paused() {
                                        "▶"
                                    } else {
                                        "Ⅱ"
                                    };
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new(symbol)
                                                    .size(18.0)
                                                    .color(Color32::WHITE),
                                            )
                                            .fill(WINE)
                                            .stroke(Stroke::NONE)
                                            .rounding(22.0)
                                            .min_size(Vec2::new(43.0, 43.0)),
                                        )
                                        .clicked()
                                    {
                                        self.toggle();
                                    }
                                    if ui.small_button("+15").clicked() {
                                        self.skip(15.0);
                                    }
                                    if ui.small_button("+30").clicked() {
                                        self.skip(30.0);
                                    }
                                    if ui.button("▶|").on_hover_text("Next chapter").clicked() {
                                        self.chapter(1);
                                    }
                                });
                            });
                            ui.horizontal(|ui| {
                                let mut offset = self.offset() as f32;
                                let max = self
                                    .player
                                    .as_ref()
                                    .map(|p| p.duration as f32)
                                    .unwrap_or(1.0)
                                    .max(1.0);
                                label(ui, format_time(offset as f64), 9.0, MUTED);
                                ui.style_mut().spacing.slider_width = (width - 140.0).max(100.0);
                                if ui
                                    .add_enabled(
                                        self.book.is_some(),
                                        egui::Slider::new(&mut offset, 0.0..=max).show_value(false),
                                    )
                                    .drag_stopped()
                                {
                                    self.play(self.progress.sentence, offset as f64);
                                }
                                label(
                                    ui,
                                    if self.book.is_some() {
                                        format_time(max as f64)
                                    } else {
                                        "No book selected".into()
                                    },
                                    9.0,
                                    MUTED,
                                );
                            });
                        },
                    );
                    ui.add_space(16.0);
                    ui.add_enabled_ui(self.book.is_some(), |ui| {
                        let old = self.progress.speed;
                        let old_offset = self.offset();
                        egui::ComboBox::from_id_salt("player-speed")
                            .width(55.0)
                            .selected_text(format!("{}×", self.progress.speed))
                            .show_ui(ui, |ui| {
                                for n in [0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0] {
                                    ui.selectable_value(
                                        &mut self.progress.speed,
                                        n,
                                        format!("{n}×"),
                                    );
                                }
                            });
                        if old != self.progress.speed {
                            self.stop();
                            self.progress.offset = old_offset;
                            self.save();
                        }
                        if ui.button("♧").on_hover_text("Add bookmark").clicked() {
                            self.add_bookmark();
                        }
                        if ui.button("☾").on_hover_text("Sleep timer").clicked() {
                            self.sleep_dialog = true;
                        }
                    });
                });
            });
    }
    fn chapter(&mut self, delta: isize) {
        if let Some(d) = &self.doc {
            let ch = (d.sentences[self.progress.sentence].chapter as isize + delta)
                .clamp(0, d.chapters.len() as isize - 1) as usize;
            self.play(d.chapters[ch].start, 0.0);
        }
    }
    fn add_bookmark(&mut self) {
        if let (Some(b), Some(d)) = (&self.book, &self.doc) {
            let s = &d.sentences[self.progress.sentence];
            let mark = Bookmark {
                id: uuid::Uuid::new_v4().to_string(),
                book: b.id,
                anchor: s.anchor.clone(),
                snippet: s.text.clone(),
                note: String::new(),
            };
            match self.store.bookmark(&mark) {
                Ok(_) => {
                    self.notice = "Bookmark saved to this sentence.".into();
                    self.bookmark_edit = Some(mark);
                }
                Err(e) => self.notice = e.to_string(),
            }
        }
    }
    fn library_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                heading(
                    ui,
                    if self.page == "Continue listening" {
                        "Pick up where you left off."
                    } else {
                        "Your library. Your listening room."
                    },
                    34.0,
                );
                label(
                    ui,
                    "A familiar shelf. A whole new way to enjoy it.",
                    12.0,
                    MUTED,
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("+  Add a book").clicked() {
                    self.import();
                }
            });
        });
        ui.add_space(25.0);
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 175.0).max(300.0);
            ui.add_sized(
                [width, 39.0],
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text("Search by title, author, series or tag…")
                    .margin(egui::Margin::symmetric(13.0, 10.0)),
            );
            egui::ComboBox::from_id_salt("sort")
                .width(136.0)
                .selected_text(["Title, A–Z", "Author, A–Z", "Recently played"][self.sort])
                .show_ui(ui, |ui| {
                    for (i, name) in ["Title, A–Z", "Author, A–Z", "Recently played"]
                        .iter()
                        .enumerate()
                    {
                        ui.selectable_value(&mut self.sort, i, *name);
                    }
                });
        });
        ui.add_space(9.0);
        ui.horizontal(|ui| {
            for (i, t) in [
                format!("All books   {}", self.books.len()),
                "In progress".into(),
                "Not started".into(),
            ]
            .iter()
            .enumerate()
            {
                let active = self.filter == i;
                if ui
                    .add(
                        egui::Button::new(RichText::new(t).size(11.0).color(if active {
                            Color32::WHITE
                        } else {
                            MUTED
                        }))
                        .fill(if active { INK } else { BG })
                        .rounding(18.0)
                        .stroke(if active {
                            Stroke::NONE
                        } else {
                            Stroke::new(1.0_f32, LINE)
                        }),
                    )
                    .clicked()
                {
                    self.filter = i;
                }
            }
        });
        ui.add_space(19.0);
        if self.books.is_empty() {
            self.empty_library(ui);
            return;
        }
        // The shelf is only re-filtered when something that affects it changes.
        let key = format!(
            "{}|{}|{}|{}|{}|{}",
            self.books_gen, self.saves, self.page, self.filter, self.sort, self.query
        );
        if key != self.view_key {
            let updated = self.store.updated_map();
            let query = self.query.to_lowercase();
            let when = |id: i64| updated.get(&id).copied().unwrap_or(0);
            let mut idx: Vec<usize> = (0..self.books.len())
                .filter(|&i| {
                    let b = &self.books[i];
                    let u = when(b.id);
                    (self.page != "Continue listening" || u > 0)
                        && (self.filter != 1 || u > 0)
                        && (self.filter != 2 || u == 0)
                        && (query.is_empty()
                            || format!("{} {} {} {}", b.title, b.author, b.series, b.tags)
                                .to_lowercase()
                                .contains(&query))
                })
                .collect();
            match self.sort {
                1 => idx.sort_by_cached_key(|&i| self.books[i].author.to_lowercase()),
                2 => idx.sort_by_key(|&i| std::cmp::Reverse(when(self.books[i].id))),
                _ => {}
            }
            self.view = idx;
            self.view_key = key;
        }
        let list = std::mem::take(&mut self.view);
        if list.is_empty() {
            heading(ui, "No books match this shelf.", 24.0);
            label(ui, "Try another search, or choose All books.", 13.0, MUTED);
        }
        let columns = (ui.available_width() / 180.0).floor().max(1.0) as usize;
        let w = (ui.available_width() - 22.0 * (columns - 1) as f32) / columns as f32;
        for row in list.chunks(columns) {
            // Every row reserves its space, but only rows on screen are drawn.
            let (rect, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 295.0), egui::Sense::hover());
            if !ui.is_rect_visible(rect) {
                continue;
            }
            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(rect), |ui| {
                ui.horizontal_top(|ui| {
                    for &i in row {
                        let b = self.books[i].clone();
                        ui.allocate_ui_with_layout(
                            Vec2::new(w, 280.0),
                            egui::Layout::top_down(egui::Align::LEFT),
                            |ui| {
                                let (r, response) = ui
                                    .allocate_exact_size(Vec2::new(w, 210.0), egui::Sense::click());
                                ui.painter()
                                    .rect_filled(r, 6.0, Color32::from_rgb(221, 213, 198));
                                if b.has_cover
                                    && !self.cover_textures.contains_key(&b.id)
                                    && self.cover_pending.insert(b.id)
                                {
                                    let _ = self.cover_tx.send((b.id, b.folder.join("cover.jpg")));
                                }
                                if let Some(tex) = self.cover_textures.get(&b.id) {
                                    ui.painter().image(
                                        tex.id(),
                                        r,
                                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                        Color32::WHITE,
                                    );
                                } else {
                                    let mut title = b.title.clone();
                                    if title.chars().count() > 60 {
                                        title = title.chars().take(57).collect::<String>() + "…";
                                    }
                                    let galley = ui.painter().layout(
                                        title,
                                        FontId::new(22.0, egui::FontFamily::Name("serif".into())),
                                        Color32::from_rgb(84, 75, 59),
                                        w - 30.0,
                                    );
                                    ui.painter()
                                        .galley(r.center() - galley.size() / 2.0, galley, INK);
                                    book_icon(
                                        ui.painter(),
                                        Rect::from_center_size(
                                            Pos2::new(r.center().x, r.bottom() - 35.0),
                                            Vec2::new(28.0, 22.0),
                                        ),
                                        MUTED,
                                    );
                                }
                                if response.clicked() {
                                    self.open(b.id);
                                }
                                ui.add_space(8.0);
                                label(ui, b.title.clone(), 12.0, INK);
                                label(ui, b.author.clone(), 10.0, MUTED);
                            },
                        );
                        ui.add_space(12.0);
                    }
                });
            });
        }
        self.view = list;
    }
    fn empty_library(&mut self, ui: &mut egui::Ui) {
        egui::Frame::none().fill(Color32::from_rgb(241,236,226)).stroke(Stroke::new(1.0_f32,Color32::from_rgb(230,222,208))).rounding(10.0).inner_margin(33.0).show(ui,|ui|{let width=ui.available_width();ui.set_min_width(width);ui.horizontal(|ui|{ui.allocate_ui_with_layout(Vec2::new(width*0.53,240.0),egui::Layout::top_down(egui::Align::LEFT),|ui|{ui.set_min_width(width*0.53);label(ui,"YOUR NEXT CHAPTER STARTS HERE",9.0,WINE);ui.add_space(16.0);heading(ui,"Give your bookshelf\na voice.",34.0);ui.add_space(9.0);ui.add(egui::Label::new(RichText::new("Connect your Calibre library and turn the books you\nalready love into your next great listen. Quiet mornings,\nlong walks, one more chapter.").size(12.0).color(Color32::from_rgb(129,121,109))));ui.add_space(19.0);if primary(ui,"Connect your library   →"){self.settings=true;}});let(r,_)=ui.allocate_exact_size(Vec2::new(width*0.43,242.0),egui::Sense::hover());self.illustration(ui.painter(),r);});});
        ui.add_space(24.0);
        ui.columns(3, |cols| {
            for (i, (title, body)) in [
                (
                    "Bring your books",
                    "Connect your Calibre library. Your\noriginal files stay untouched.",
                ),
                (
                    "Find your voice",
                    "Choose a natural local voice and preview\na passage from your own book.",
                ),
                (
                    "Make yourself comfortable",
                    "Listen at your pace. We’ll remember\nwhere you left off.",
                ),
            ]
            .iter()
            .enumerate()
            {
                line(&mut cols[i]);
                cols[i].add_space(16.0);
                cols[i].label(
                    RichText::new(format!("0{}", i + 1))
                        .font(FontId::new(23.0, egui::FontFamily::Name("serif".into())))
                        .color(Color32::from_rgb(184, 169, 149)),
                );
                cols[i].add_space(7.0);
                label(&mut cols[i], *title, 12.0, INK);
                label(&mut cols[i], *body, 11.0, MUTED);
            }
        });
        ui.add_space(22.0);
        label(
            ui,
            "◇   No subscriptions. No cloud narration. Just you and a good book.",
            11.0,
            MUTED,
        );
    }
    fn illustration(&self, p: &egui::Painter, r: Rect) {
        let center = r.center();
        let scale = (r.width() / 330.0).min(1.1);
        let pos = |x: f32, y: f32| center + Vec2::new((x - 180.0) * scale, (y - 125.0) * scale);
        p.circle_filled(
            pos(180.0, 119.0),
            91.0 * scale,
            Color32::from_rgb(232, 223, 208),
        );
        p.add(egui::Shape::ellipse_filled(
            pos(180.0, 216.0),
            Vec2::new(120.0, 12.0) * scale,
            Color32::from_rgb(222, 212, 194),
        ));
        for (points, color) in [
            (
                vec![
                    (72., 79.),
                    (127., 66.),
                    (180., 86.),
                    (180., 204.),
                    (127., 184.),
                    (72., 193.),
                ],
                Color32::from_rgb(182, 170, 143),
            ),
            (
                vec![
                    (180., 86.),
                    (234., 66.),
                    (290., 79.),
                    (290., 193.),
                    (234., 184.),
                    (180., 204.),
                ],
                Color32::from_rgb(175, 160, 131),
            ),
            (
                vec![
                    (80., 67.),
                    (133., 58.),
                    (180., 82.),
                    (180., 191.),
                    (133., 174.),
                    (80., 181.),
                ],
                Color32::from_rgb(255, 252, 241),
            ),
            (
                vec![
                    (180., 82.),
                    (231., 58.),
                    (282., 67.),
                    (282., 181.),
                    (231., 174.),
                    (180., 191.),
                ],
                Color32::from_rgb(244, 237, 223),
            ),
        ] {
            p.add(egui::Shape::convex_polygon(
                points.into_iter().map(|(x, y)| pos(x, y)).collect(),
                color,
                Stroke::NONE,
            ));
        }
        p.line_segment(
            [pos(180., 82.), pos(180., 191.)],
            Stroke::new(1.5_f32, Color32::from_rgb(214, 198, 171)),
        );
        for i in 0..5 {
            let y = 91. + i as f32 * 15.;
            p.line_segment(
                [pos(96., y), pos(161., y + 8.)],
                Stroke::new(1.5_f32, Color32::from_rgb(200, 189, 169)),
            );
            p.line_segment(
                [pos(200., y + 8.), pos(266., y)],
                Stroke::new(1.5_f32, Color32::from_rgb(200, 189, 169)),
            );
        }
        p.circle_filled(pos(260., 165.), 29. * scale, WINE);
        p.add(egui::Shape::convex_polygon(
            vec![pos(253., 153.), pos(272., 165.), pos(253., 177.)],
            BG,
            Stroke::NONE,
        ));
        for (x, y, len) in [
            (46., 100., 18.),
            (36., 106., 6.),
            (310., 86., 22.),
            (321., 92., 10.),
        ] {
            p.line_segment(
                [pos(x, y), pos(x, y + len)],
                Stroke::new(2.3_f32, Color32::from_rgb(177, 156, 128)),
            );
        }
    }
    fn import(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("Ebooks", &["epub", "azw3", "mobi", "pdf"])
            .pick_file()
        {
            let (c, s, tx) = (self.config.clone(), self.store.clone(), self.tx.clone());
            self.busy = true;
            std::thread::spawn(move || match library::import(&c, &s, &path) {
                Ok(_) => {
                    let _ = tx.send(Message::Books(library::books(&c, &s)));
                }
                Err(e) => {
                    let _ = tx.send(Message::Notice(e.to_string()));
                }
            });
        }
    }
    fn reader(&mut self, ui: &mut egui::Ui) {
        let (Some(b), Some(d)) = (self.book.clone(), self.doc.clone()) else {
            return;
        };
        let index = self.progress.sentence;
        let ch = &d.chapters[d.sentences[index].chapter];
        if ui.small_button("← Back to library").clicked() {
            self.page = "Library".into();
        }
        ui.add_space(12.0);
        heading(ui, &b.title, 32.0);
        label(
            ui,
            format!("{}  ·  {} chapters", b.author, d.chapters.len()),
            12.0,
            MUTED,
        );
        ui.add_space(15.0);
        ui.horizontal_wrapped(|ui| {
            let old = self.progress.voice.clone();
            egui::ComboBox::from_id_salt("voice")
                .selected_text(
                    self.voices
                        .iter()
                        .find(|v| v.id == old)
                        .map(|v| format!("{} · {}", v.name, v.accent))
                        .unwrap_or(old.clone()),
                )
                .width(200.0)
                .show_ui(ui, |ui| {
                    for v in &self.voices {
                        ui.selectable_value(
                            &mut self.progress.voice,
                            v.id.clone(),
                            format!("{} · {} · {}", v.name, v.accent, v.gender),
                        );
                    }
                });
            if old != self.progress.voice {
                self.save();
                self.stop();
                self.progress.offset = 0.0;
                self.save();
            }
            if ui.button("▷ Preview voice").clicked() {
                self.preview(d.sentences[index].text.clone());
            }
            if ui.button("Generate book").clicked() {
                let (n, tx, voice, footnotes) = (
                    self.narrator.clone(),
                    self.tx.clone(),
                    self.progress.voice.clone(),
                    self.progress.footnotes,
                );
                std::thread::spawn(move || {
                    let r = n.enqueue(b.id, &voice, footnotes);
                    let _ = tx.send(Message::Notice(
                        r.map(|_| "Added to narration queue".into())
                            .unwrap_or_else(|e| e.to_string()),
                    ));
                });
            }
            if ui.button("Export M4B").clicked() {
                let (n, tx, voice, footnotes) = (
                    self.narrator.clone(),
                    self.tx.clone(),
                    self.progress.voice.clone(),
                    self.progress.footnotes,
                );
                self.busy = true;
                std::thread::spawn(move || {
                    let _ = tx.send(Message::Export(n.export(b.id, &voice, footnotes)));
                });
            }
        });
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("chapter")
                .width(260.0)
                .selected_text(&ch.title)
                .show_ui(ui, |ui| {
                    for c in &d.chapters {
                        if ui
                            .selectable_label(c.start <= index && index < c.end, &c.title)
                            .clicked()
                        {
                            self.play(c.start, 0.0);
                        }
                    }
                });
            if ui
                .checkbox(&mut self.progress.footnotes, "Read footnotes")
                .changed()
            {
                let anchor = d.sentences[index].anchor.clone();
                self.stop();
                match text::load(&self.config, &b, self.progress.footnotes) {
                    Ok(doc) => {
                        self.progress.sentence = doc
                            .sentences
                            .iter()
                            .position(|s| s.anchor == anchor)
                            .unwrap_or(0);
                        self.doc = Some(doc);
                        self.progress.offset = 0.0;
                        self.save();
                    }
                    Err(e) => self.notice = e.to_string(),
                }
            }
            label(
                ui,
                format!("Sentence {} of {}", index + 1, d.sentences.len()),
                11.0,
                MUTED,
            );
        });
        ui.add_space(17.0);
        line(ui);
        ui.add_space(18.0);
        if !d.warning.is_empty() {
            label(ui, &d.warning, 12.0, WINE);
            ui.add_space(12.0);
        }
        label(
            ui,
            format!("CHAPTER {}", d.sentences[index].chapter + 1),
            10.0,
            WINE,
        );
        heading(ui, &ch.title, 25.0);
        label(ui, "Select a sentence to listen from there.", 11.0, MUTED);
        ui.add_space(20.0);
        for (i, s) in d.sentences.iter().enumerate().take(ch.end).skip(ch.start) {
            let response = egui::Frame::none()
                .fill(if i == index { TINT } else { BG })
                .rounding(5.0)
                .inner_margin(egui::Margin::symmetric(12.0, 5.0))
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(&s.text)
                                .font(FontId::new(20.0, egui::FontFamily::Name("serif".into()))),
                        )
                        .sense(egui::Sense::click()),
                    )
                })
                .inner;
            if response.clicked() {
                self.play(i, 0.0);
            }
            if s.pause_ms >= 350 {
                ui.add_space(13.0);
            }
        }
    }
    fn bookmarks(&mut self, ui: &mut egui::Ui) {
        heading(ui, "Keep the good parts.", 34.0);
        label(
            ui,
            "Saved places, anchored to the words — even when you change voices.",
            12.0,
            MUTED,
        );
        ui.add_space(25.0);
        let marks = self.store.bookmarks(None).unwrap_or_default();
        if marks.is_empty() {
            heading(ui, "Some words are worth keeping.", 25.0);
            label(
                ui,
                "Tap the bookmark button while listening to save your place.",
                13.0,
                MUTED,
            );
        }
        for mark in marks {
            egui::Frame::none().fill(Color32::from_rgb(255,252,247)).inner_margin(20.0).rounding(7.0).stroke(Stroke::new(1.0_f32,LINE)).show(ui,|ui|{label(ui,self.books.iter().find(|b|b.id==mark.book).map(|b|b.title.as_str()).unwrap_or("Book"),12.0,WINE);heading(ui,&mark.snippet,19.0);if !mark.note.is_empty(){label(ui,&mark.note,12.0,MUTED);}ui.horizontal(|ui|{if ui.button("Listen here").clicked(){if let Ok(b)=library::book(&self.config,&self.store,mark.book){if let Ok(d)=text::load(&self.config,&b,self.progress.footnotes){if let Some(i)=d.sentences.iter().position(|s|s.anchor==mark.anchor){self.save();self.stop();self.progress=self.store.progress(b.id);self.book=Some(b);self.doc=Some(d);self.page="Now listening".into();self.play(i,0.0);}else{self.notice="The saved text is hidden or this book changed. Try including footnotes.".into();}}}}if ui.button("Edit note").clicked(){self.bookmark_edit=Some(mark.clone());}if ui.button("Delete").clicked(){let _=self.store.delete_bookmark(&mark.id);}});});
            ui.add_space(12.0);
        }
    }
    fn queue(&mut self, ui: &mut egui::Ui) {
        heading(ui, "Ready when you are.", 34.0);
        label(
            ui,
            "Generate ahead on your server. Paused work stays saved across restarts.",
            12.0,
            MUTED,
        );
        ui.add_space(27.0);
        let jobs = self.store.jobs().unwrap_or_default();
        if jobs.is_empty() {
            heading(ui, "A little preparation. Hours of listening.", 25.0);
            label(
                ui,
                "Open a book and choose Generate book to add it here.",
                13.0,
                MUTED,
            );
        }
        for mut job in jobs {
            heading(ui, &job.title, 22.0);
            label(
                ui,
                format!(
                    "{} · {} · {} / {} sentences",
                    job.voice, job.status, job.done, job.total
                ),
                12.0,
                MUTED,
            );
            ui.add(
                egui::ProgressBar::new(job.done as f32 / job.total.max(1) as f32)
                    .fill(WINE)
                    .show_percentage(),
            );
            if !job.error.is_empty() {
                label(ui, &job.error, 12.0, WINE);
            }
            ui.horizontal(|ui| {
                if ["queued", "generating"].contains(&job.status.as_str()) {
                    if ui.button("Pause").clicked() {
                        job.status = "paused".into();
                        let _ = self.store.job(&job);
                    }
                } else if ui.button("Resume").clicked() {
                    job.status = "queued".into();
                    job.error.clear();
                    let _ = self.store.job(&job);
                }
                if ui.button("Cancel").clicked() {
                    job.status = "cancelled".into();
                    let _ = self.store.job(&job);
                }
            });
            ui.add_space(17.0);
            line(ui);
            ui.add_space(17.0);
        }
    }
    fn dictionary(&mut self, ui: &mut egui::Ui) {
        heading(ui, "Every name, just right.", 34.0);
        label(
            ui,
            "Only passages containing a changed pronunciation need new audio.",
            12.0,
            MUTED,
        );
        ui.add_space(25.0);
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                label(ui, "Written word or name", 11.0, MUTED);
                ui.add_sized(
                    [260.0, 35.0],
                    egui::TextEdit::singleline(&mut self.dict_word),
                );
            });
            ui.vertical(|ui| {
                label(ui, "Speak it as", 11.0, MUTED);
                ui.add_sized(
                    [260.0, 35.0],
                    egui::TextEdit::singleline(&mut self.dict_spoken),
                );
            });
        });
        ui.horizontal(|ui| {
            ui.add_enabled(
                self.book.is_some(),
                egui::Checkbox::new(&mut self.dict_scope, "Only this book"),
            );
            if ui.button("▷ Preview").clicked() {
                if !self.dict_spoken.trim().is_empty() {
                    self.preview(self.dict_spoken.clone());
                }
            }
            if primary(ui, "Save pronunciation") {
                let p = Pronunciation {
                    id: if self.dict_edit.is_empty() {
                        uuid::Uuid::new_v4().to_string()
                    } else {
                        self.dict_edit.clone()
                    },
                    book: if self.dict_scope {
                        self.book.as_ref().map(|b| b.id).unwrap_or(0)
                    } else {
                        0
                    },
                    word: self.dict_word.clone(),
                    spoken: self.dict_spoken.clone(),
                };
                match self.store.pronunciation(&p) {
                    Ok(_) => {
                        self.dict_word.clear();
                        self.dict_spoken.clear();
                        self.dict_edit.clear();
                        self.notice = "Pronunciation saved.".into();
                    }
                    Err(e) => self.notice = e.to_string(),
                }
            }
        });
        ui.add_space(25.0);
        line(ui);
        ui.add_space(15.0);
        let entries = self
            .store
            .dictionary(self.book.as_ref().map(|b| b.id).unwrap_or(0))
            .unwrap_or_default();
        if entries.is_empty() {
            label(
                ui,
                "No pronunciations yet. Your original book text is always preserved.",
                12.0,
                MUTED,
            );
        }
        for p in entries {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    heading(ui, format!("{}  →  {}", p.word, p.spoken), 21.0);
                    label(
                        ui,
                        if p.book == 0 {
                            "All books"
                        } else {
                            "This book"
                        },
                        10.0,
                        MUTED,
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Delete").clicked() {
                        let _ = self.store.delete_pronunciation(&p.id);
                    }
                    if ui.button("Edit").clicked() {
                        self.dict_edit = p.id;
                        self.dict_word = p.word;
                        self.dict_spoken = p.spoken;
                        self.dict_scope = p.book != 0;
                    }
                });
            });
            ui.add_space(12.0);
            line(ui);
            ui.add_space(12.0);
        }
    }
    fn dialogs(&mut self, ctx: &egui::Context) {
        if self.settings {
            let mut open = true;
            egui::Window::new("Your library, your server")
                .open(&mut open)
                .resizable(false)
                .collapsible(false)
                .default_width(570.0)
                .show(ctx, |ui| {
                    label(
                        ui,
                        "Connect your real books and local narration service.",
                        13.0,
                        MUTED,
                    );
                    ui.add_space(15.0);
                    label(
                        ui,
                        "Calibre library folder (contains metadata.db)",
                        11.0,
                        MUTED,
                    );
                    ui.horizontal(|ui| {
                        ui.add_sized(
                            [420.0, 32.0],
                            egui::TextEdit::singleline(&mut self.config.library),
                        );
                        if ui.button("Browse…").clicked() {
                            if let Some(p) = rfd::FileDialog::new().pick_folder() {
                                self.config.library = p.to_string_lossy().into();
                            }
                        }
                    });
                    ui.add_space(8.0);
                    label(ui, "Calibre Content Server address (optional)", 11.0, MUTED);
                    ui.add_sized(
                        [550.0, 32.0],
                        egui::TextEdit::singleline(&mut self.config.content_server)
                            .hint_text("https://calibre.home"),
                    );
                    ui.add_space(8.0);
                    label(ui, "Local speech service", 11.0, MUTED);
                    ui.add_sized(
                        [550.0, 32.0],
                        egui::TextEdit::singleline(&mut self.config.engine_url),
                    );
                    ui.add_space(9.0);
                    ui.horizontal(|ui| {
                        label(ui, "Audio cache limit", 11.0, MUTED);
                        ui.add(
                            egui::DragValue::new(&mut self.config.cache_gb)
                                .range(1..=1000)
                                .suffix(" GB"),
                        );
                    });
                    ui.add_space(14.0);
                    label(
                        ui,
                        "The Calibre library is opened read-only. It is never modified.",
                        11.0,
                        MUTED,
                    );
                    label(
                        ui,
                        "Start the supplied Docker speech service for Kokoro or Piper voices.",
                        11.0,
                        MUTED,
                    );
                    label(
                        ui,
                        "Use the browser player for HTTPS/PWA and cross-device server access.",
                        11.0,
                        MUTED,
                    );
                    ui.add_space(15.0);
                    ui.checkbox(&mut self.config.share_browser,"Share this library with my browsers (restart required)");
                    if self.config.share_browser{
                        ui.horizontal(|ui|{label(ui,"Browser port",11.0,MUTED);ui.add(egui::DragValue::new(&mut self.config.port).range(1024..=65535));});
                        label(ui,"Browser password ? 12+ characters; leave blank to keep the existing one",11.0,MUTED);
                        ui.add_sized([550.0,32.0],egui::TextEdit::singleline(&mut self.password).password(true));
                        if self.browser_running && ui.button("Open browser player").clicked(){ctx.open_url(egui::OpenUrl::new_tab(format!("http://localhost:{}",self.config.port)));}
                    }
                    ui.add_space(15.0);
                    ui.horizontal(|ui| {
                        if primary(ui, "Save & connect") {
                            if !self.password.is_empty(){
                                if self.password.chars().count()<12{self.notice="Use at least 12 characters for the browser password.".into();return;}
                                use argon2::{Argon2,PasswordHasher,password_hash::SaltString};
                                match Argon2::default().hash_password(self.password.as_bytes(),&SaltString::generate(&mut rand::rngs::OsRng)){
                                    Ok(hash)=>self.config.password_hash=hash.to_string(),Err(e)=>{self.notice=e.to_string();return;}
                                }
                                self.password.clear();
                            }
                            if self.config.share_browser && self.config.password_hash.is_empty(){self.notice="Set a browser password before sharing your library.".into();return;}
                            match self.config.save() {
                                Ok(_) => {
                                    self.narrator =
                                        Narrator::new(self.config.clone(), self.store.clone());
                                    if !self.browser_running{self.start_worker();}
                                    self.reload();
                                    self.load_voices();
                                    self.settings = false;
                                    self.notice = "Connection saved. Checking your library…".into();
                                }
                                Err(e) => self.notice = e.to_string(),
                            }
                        }
                        if ui.button("Import a book instead").clicked() {
                            self.import();
                        }
                    });
                });
            if !open {
                self.settings = false;
            }
        }
        if self.link_dialog {
            let mut open = true;
            egui::Window::new("Open a Calibre book link")
                .open(&mut open)
                .collapsible(false)
                .default_width(500.0)
                .show(ctx, |ui| {
                    label(
                        ui,
                        "Only your configured Content Server address is accepted.",
                        12.0,
                        MUTED,
                    );
                    ui.add_sized([480.0, 35.0], egui::TextEdit::singleline(&mut self.link));
                    if primary(ui, "Open book") {
                        match library::link_id(&self.config.content_server, &self.link) {
                            Ok(id) => {
                                self.open(id);
                                self.link_dialog = false;
                            }
                            Err(e) => self.notice = e.to_string(),
                        }
                    }
                });
            if !open {
                self.link_dialog = false;
            }
        }
        if self.sleep_dialog {
            let mut open = true;
            egui::Window::new("One more chapter. Then rest.")
                .open(&mut open)
                .collapsible(false)
                .default_width(440.0)
                .show(ctx, |ui| {
                    label(
                        ui,
                        "Audio fades gently during the last 10 seconds.",
                        12.0,
                        MUTED,
                    );
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        for n in [5, 15, 30, 45, 60] {
                            if ui.button(format!("{n} min")).clicked() {
                                self.sleep = Some(Instant::now() + Duration::from_secs(n * 60));
                                self.sleep_end = false;
                                self.sleep_dialog = false;
                            }
                        }
                    });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::DragValue::new(&mut self.custom_minutes)
                                .range(1..=1440)
                                .suffix(" minutes"),
                        );
                        if ui.button("Set custom").clicked() {
                            self.sleep = Some(
                                Instant::now()
                                    + Duration::from_secs(self.custom_minutes as u64 * 60),
                            );
                            self.sleep_end = false;
                            self.sleep_dialog = false;
                        }
                    });
                    ui.horizontal(|ui| {
                        if ui.button("End of chapter").clicked() {
                            self.sleep_end = true;
                            self.sleep = None;
                            self.sleep_dialog = false;
                        }
                        if ui.button("+10 minutes").clicked() {
                            self.sleep = Some(
                                self.sleep.unwrap_or_else(Instant::now).max(Instant::now())
                                    + Duration::from_secs(600),
                            );
                            self.sleep_end = false;
                        }
                        if ui.button("Turn off").clicked() {
                            self.sleep = None;
                            self.sleep_end = false;
                        }
                    });
                    if let Some(end) = self.sleep {
                        label(
                            ui,
                            format!(
                                "Time remaining: {}",
                                format_time(
                                    end.saturating_duration_since(Instant::now()).as_secs_f64()
                                )
                            ),
                            12.0,
                            WINE,
                        );
                    } else if self.sleep_end {
                        label(ui, "Stopping at the end of this chapter", 12.0, WINE);
                    }
                });
            if !open {
                self.sleep_dialog = false;
            }
        }
        if let Some(mut mark) = self.bookmark_edit.clone() {
            let mut open = true;
            egui::Window::new("A place to come back to")
                .open(&mut open)
                .collapsible(false)
                .default_width(480.0)
                .show(ctx, |ui| {
                    heading(ui, &mark.snippet, 19.0);
                    ui.add_space(12.0);
                    label(ui, "Your note (optional)", 11.0, MUTED);
                    ui.add_sized([460.0, 90.0], egui::TextEdit::multiline(&mut mark.note));
                    if primary(ui, "Save note") {
                        let _ = self.store.bookmark(&mark);
                        self.bookmark_edit = None;
                    }
                });
            if self.bookmark_edit.is_some() {
                self.bookmark_edit = if open { Some(mark) } else { None };
            }
        }
    }
}
impl eframe::App for Desktop {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.frames += 1;
        self.messages(ctx);
        if self.last_save.elapsed() > Duration::from_secs(5) && !self.paused() {
            self.save();
        }
        let finished = self
            .player
            .as_ref()
            .and_then(|p| p.sink.as_ref())
            .is_some_and(|s| s.empty());
        if finished {
            let preview = self.player.as_ref().is_some_and(|p| p.preview);
            if let Some(p) = &mut self.player {
                p.sink = None;
                p.preview = false;
            }
            if !preview {
                if let Some(d) = &self.doc {
                    let next = self.progress.sentence + 1;
                    let chapter_end = next == d.sentences.len()
                        || d.sentences[next].chapter != d.sentences[self.progress.sentence].chapter;
                    if self.sleep_end && chapter_end {
                        self.sleep_end = false;
                        self.progress.sentence = next.min(d.sentences.len() - 1);
                        self.progress.offset = 0.0;
                        self.save();
                        self.notice = "Sleep timer finished. Rest well.".into();
                    } else if next < d.sentences.len() {
                        self.play(next, 0.0);
                    } else {
                        self.notice = "You’ve reached the end of this book.".into();
                        self.save();
                    }
                }
            }
        }
        let mut remaining = self
            .sleep
            .map(|s| s.saturating_duration_since(Instant::now()).as_secs_f64());
        if self.sleep_end {
            if let Some(d) = &self.doc {
                let i = self.progress.sentence;
                if i + 1 == d.sentences.len()
                    || d.sentences[i + 1].chapter != d.sentences[i].chapter
                {
                    remaining = self
                        .player
                        .as_ref()
                        .map(|p| (p.duration - self.offset()) / self.progress.speed as f64);
                }
            }
        }
        if let Some(p) = &self.player {
            if let Some(s) = &p.sink {
                s.set_volume(
                    remaining
                        .map(|r| (r / 10.0).clamp(0.0, 1.0) as f32)
                        .unwrap_or(1.0),
                );
            }
        }
        if self.sleep.is_some_and(|s| Instant::now() >= s) {
            if let Some(s) = self.player.as_ref().and_then(|p| p.sink.as_ref()) {
                s.pause();
            }
            self.sleep = None;
            self.save();
            self.notice = "Sleep timer finished. Rest well.".into();
        }
        self.player_bar(ctx);
        self.sidebar(ctx);
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(BG)
                    .inner_margin(egui::Margin::symmetric(38.0, 0.0)),
            )
            .show(ctx, |ui| {
                ui.add_space(25.0);
                ui.horizontal(|ui| {
                    label(
                        ui,
                        format!(
                            "Your library  /  {}",
                            if self.page == "Library" {
                                "All books"
                            } else {
                                &self.page
                            }
                        ),
                        11.0,
                        MUTED,
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("↗  Open Calibre link")
                                        .size(11.0)
                                        .color(MUTED),
                                )
                                .frame(false),
                            )
                            .clicked()
                        {
                            self.link_dialog = true;
                        }
                    });
                });
                ui.add_space(18.0);
                line(ui);
                ui.add_space(28.0);
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        match self.page.as_str() {
                            "Library" | "Continue listening" => self.library_ui(ui),
                            "Now listening" => self.reader(ui),
                            "Bookmarks" => self.bookmarks(ui),
                            "Narration queue" => self.queue(ui),
                            "Pronunciations" => self.dictionary(ui),
                            _ => {}
                        }
                        if self.busy {
                            ui.add_space(14.0);
                            ui.horizontal(|ui| {
                                ui.spinner();
                                label(ui, "Working on your library…", 12.0, MUTED);
                            });
                        }
                        if !self.notice.is_empty() {
                            ui.add_space(20.0);
                            egui::Frame::none()
                                .fill(TINT)
                                .rounding(6.0)
                                .inner_margin(12.0)
                                .show(ui, |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        label(ui, &self.notice, 11.0, WINE);
                                        if ui.small_button("Dismiss").clicked() {
                                            self.notice.clear();
                                        }
                                    });
                                });
                        }
                        ui.add_space(20.0);
                    });
            });
        self.dialogs(ctx);
        if self.shots.is_some() && self.frames >= 120 && !self.screenshot_requested {
            self.screenshot_requested = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
        }
        for event in ctx.input(|i| i.events.clone()) {
            if let egui::Event::Screenshot { image, .. } = event {
                if let Some(path) = &self.shots {
                    if let Some(parent) = path.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let bytes: Vec<_> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
                    if let Err(e) = image::save_buffer(
                        path,
                        &bytes,
                        image.size[0] as u32,
                        image.size[1] as u32,
                        image::ColorType::Rgba8,
                    ) {
                        eprintln!("Screenshot failed: {e}");
                    }
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
        ctx.request_repaint_after(Duration::from_millis(16));
    }
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.worker_version
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.save();
    }
}
fn format_time(n: f64) -> String {
    let n = n.max(0.0) as u64;
    format!("{}:{:02}", n / 60, n % 60)
}

fn progress_key(p: &Progress) -> String {
    serde_json::json!([p.sentence, p.offset, p.voice, p.speed, p.footnotes]).to_string()
}
