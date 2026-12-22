use crate::{
    library,
    store::{Config, Job, Pronunciation, Store},
    text::{Document, Sentence},
};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

#[derive(Clone, Serialize, Deserialize)]
pub struct Voice {
    pub id: String,
    pub name: String,
    pub accent: String,
    pub gender: String,
    pub engine: String,
}
pub trait Engine: Send + Sync {
    fn synthesize(&self, text: &str, voice: &str, pause_ms: u32) -> Result<Vec<u8>>;
    fn voices(&self) -> Result<Vec<Voice>>;
}
pub struct HttpEngine {
    pub url: String,
}
impl Engine for HttpEngine {
    fn synthesize(&self, text: &str, voice: &str, pause_ms: u32) -> Result<Vec<u8>> {
        let response=reqwest::blocking::Client::builder().timeout(std::time::Duration::from_secs(300)).build()?.post(format!("{}/synthesize",self.url.trim_end_matches('/'))).json(&serde_json::json!({"text":text,"voice":voice,"pause_ms":pause_ms})).send().context("Local narration service is unavailable. Start the speech container and check its model downloads.")?;
        if !response.status().is_success() {
            anyhow::bail!("Narration: {}", response.text()?);
        }
        Ok(response.bytes()?.to_vec())
    }
    fn voices(&self) -> Result<Vec<Voice>> {
        Ok(reqwest::blocking::Client::builder()
            .timeout(std::time::Duration::from_secs(10))
            .build()?
            .get(format!("{}/voices", self.url.trim_end_matches('/')))
            .send()
            .context("Connect the local narration service to load its installed voices")?
            .error_for_status()?
            .json()?)
    }
}
#[derive(Clone)]
pub struct Narrator {
    pub config: Config,
    pub store: Store,
    pub engine: Arc<dyn Engine>,
    pub gate: Arc<Mutex<()>>,
    documents: Arc<Mutex<std::collections::HashMap<(i64, bool), CachedDocument>>>,
}
struct CachedDocument {
    path: PathBuf,
    length: u64,
    modified: std::time::SystemTime,
    doc: Arc<Document>,
}
#[derive(Clone, Serialize)]
pub struct Clip {
    pub key: String,
    pub duration: f64,
    #[serde(skip)]
    pub path: PathBuf,
}
pub fn pronounce(text: &str, entries: &[Pronunciation]) -> String {
    // One pass over source text prevents replacement cascades. Per-book entries win.
    let mut terms = std::collections::BTreeMap::new();
    for e in entries {
        terms.insert(e.word.to_lowercase(), e.spoken.clone());
    }
    let mut keys: Vec<_> = terms.keys().cloned().collect();
    keys.sort_by_key(|s| std::cmp::Reverse(s.len()));
    if keys.is_empty() {
        return text.to_owned();
    }
    let pattern = format!(
        "(?i)(?:{})",
        keys.iter()
            .map(|s| regex::escape(s))
            .collect::<Vec<_>>()
            .join("|")
    );
    let re = regex::Regex::new(&pattern).unwrap();
    re.replace_all(text, |caps: &regex::Captures| {
        let m = caps.get(0).unwrap();
        let is_word = |c: char| c.is_alphanumeric() || c == '_';
        let left = m.as_str().chars().next().is_some_and(is_word)
            && text[..m.start()].chars().next_back().is_some_and(is_word);
        let right = m.as_str().chars().next_back().is_some_and(is_word)
            && text[m.end()..].chars().next().is_some_and(is_word);
        if left || right {
            return m.as_str().to_owned();
        }
        terms
            .get(&caps[0].to_lowercase())
            .cloned()
            .unwrap_or_else(|| caps[0].to_owned())
    })
    .into_owned()
}
impl Narrator {
    pub fn new(config: Config, store: Store) -> Self {
        Self {
            engine: Arc::new(HttpEngine {
                url: config.engine_url.clone(),
            }),
            config,
            store,
            gate: Arc::new(Mutex::new(())),
            documents: Default::default(),
        }
    }
    pub fn document(&self, book: i64, footnotes: bool) -> Result<Arc<Document>> {
        {
            let cache = self.documents.lock().unwrap();
            if let Some(c) = cache.get(&(book, footnotes)) {
                if let Ok(meta) = std::fs::metadata(&c.path) {
                    if meta.len() == c.length && meta.modified()? == c.modified {
                        return Ok(c.doc.clone());
                    }
                }
            }
        }
        let b = library::book(&self.config, &self.store, book)?;
        let meta = std::fs::metadata(&b.file)?;
        let doc = Arc::new(crate::text::load(&self.config, &b, footnotes)?);
        let mut cache = self.documents.lock().unwrap();
        if cache.len() >= 4 {
            cache.clear();
        }
        cache.insert(
            (book, footnotes),
            CachedDocument {
                path: b.file,
                length: meta.len(),
                modified: meta.modified()?,
                doc: doc.clone(),
            },
        );
        Ok(doc)
    }
    pub fn clip(&self, s: &Sentence, voice: &str, entries: &[Pronunciation]) -> Result<Clip> {
        let spoken = pronounce(&s.text, entries);
        // Include pipeline version. A dictionary change only changes affected spoken text.
        let key = hex::encode(Sha256::digest(serde_json::to_vec(&serde_json::json!([
            "shelf-v1",
            self.config.engine_url,
            voice,
            spoken,
            s.pause_ms
        ]))?));
        let path = self.config.cache.join(format!("{key}.wav"));
        let _guard = self.gate.lock().unwrap();
        if !path.exists() {
            let bytes = self.engine.synthesize(&spoken, voice, s.pause_ms)?;
            let wav = hound::WavReader::new(std::io::Cursor::new(&bytes))
                .context("Narrator returned invalid audio")?;
            anyhow::ensure!(wav.duration() > 0, "Narrator returned empty audio");
            trim_cache(&self.config, bytes.len() as u64)?;
            let tmp = path.with_extension("tmp");
            std::fs::write(&tmp, &bytes)?;
            std::fs::rename(tmp, &path)?;
        }
        let wav = hound::WavReader::open(&path)?;
        let duration = wav.duration() as f64 / wav.spec().sample_rate as f64;
        // Cache recency is independent of the source library and changes no book bytes.
        if let Ok(file) = std::fs::OpenOptions::new().write(true).open(&path) {
            let _ = file.set_modified(std::time::SystemTime::now());
        }
        Ok(Clip {
            key,
            duration,
            path,
        })
    }
    pub fn book_clip(&self, book: i64, index: usize, voice: &str, footnotes: bool) -> Result<Clip> {
        let d = self.document(book, footnotes)?;
        self.clip(
            d.sentences.get(index).context("Sentence not found")?,
            voice,
            &self.store.dictionary(book)?,
        )
    }
    pub fn preview(&self, text: &str, voice: &str, book: i64) -> Result<Clip> {
        anyhow::ensure!(
            text.chars().count() <= 4000,
            "Preview is limited to 4,000 characters"
        );
        self.clip(
            &Sentence {
                anchor: String::new(),
                text: text.into(),
                chapter: 0,
                pause_ms: 150,
            },
            voice,
            &self.store.dictionary(book)?,
        )
    }
    pub fn enqueue(&self, book: i64, voice: &str, footnotes: bool) -> Result<()> {
        let b = library::book(&self.config, &self.store, book)?;
        let d = self.document(book, footnotes)?;
        self.store.job(&Job {
            book,
            title: b.title,
            voice: voice.into(),
            footnotes,
            status: "queued".into(),
            done: 0,
            total: d.sentences.len(),
            error: String::new(),
        })
    }
    pub fn work_once(&self) -> Result<bool> {
        let Some(mut job) = self
            .store
            .jobs()?
            .into_iter()
            .find(|j| ["queued", "generating"].contains(&j.status.as_str()))
        else {
            return Ok(false);
        };
        let result = (|| -> Result<()> {
            let d = self.document(job.book, job.footnotes)?;
            if job.done >= d.sentences.len() {
                job.status = "complete".into();
                self.store.job(&job)?;
                return Ok(());
            }
            self.clip(
                &d.sentences[job.done],
                &job.voice,
                &self.store.dictionary(job.book)?,
            )?;
            // Re-read status so a pause/cancel during synthesis is not overwritten.
            if let Some(latest) = self.store.jobs()?.into_iter().find(|j| j.book == job.book) {
                if latest.voice != job.voice
                    || latest.footnotes != job.footnotes
                    || latest.done != job.done
                {
                    return Ok(());
                }
                job.status = latest.status;
            }
            job.done += 1;
            if ["queued", "generating"].contains(&job.status.as_str()) {
                job.status = if job.done == d.sentences.len() {
                    "complete"
                } else {
                    "generating"
                }
                .into();
            }
            self.store.job(&job)?;
            Ok(())
        })();
        if let Err(e) = result {
            job.status = "error".into();
            job.error = e.to_string();
            self.store.job(&job)?;
        }
        Ok(true)
    }
    pub fn export(&self, book: i64, voice: &str, footnotes: bool) -> Result<PathBuf> {
        let b = library::book(&self.config, &self.store, book)?;
        let doc = self.document(book, footnotes)?;
        let dir = self
            .config
            .data
            .join("exports")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&dir)?;
        let wav_path = dir.join("book.pcm");
        let meta_path = dir.join("chapters.txt");
        use std::io::Write;
        let mut writer = std::io::BufWriter::new(std::fs::File::create(&wav_path)?);
        let entries = self.store.dictionary(book)?;
        let mut times = vec![0u64];
        let mut samples = 0u64;
        narrate_ordered(&doc, |s| {
            let clip = self.clip(s, voice, &entries)?;
            let mut reader = hound::WavReader::open(&clip.path)?;
            anyhow::ensure!(
                reader.spec().sample_rate == 24000
                    && reader.spec().channels == 1
                    && reader.spec().bits_per_sample == 16,
                "Export requires normalized 24 kHz mono PCM audio"
            );
            for sample in reader.samples::<i16>() {
                writer.write_all(&sample?.to_le_bytes())?;
                samples += 1;
            }
            times.push(samples * 1000 / 24000);
            Ok(())
        })?;
        writer.flush()?;
        drop(writer);
        fn escape(s: &str) -> String {
            s.replace('\\', "\\\\")
                .replace('=', "\\=")
                .replace(';', "\\;")
                .replace('#', "\\#")
                .replace(['\r', '\n'], " ")
        }
        let mut meta = format!(
            ";FFMETADATA1\ntitle={}\nartist={}\n",
            escape(&b.title),
            escape(&b.author)
        );
        for ch in &doc.chapters {
            meta.push_str(&format!(
                "[CHAPTER]\nTIMEBASE=1/1000\nSTART={}\nEND={}\ntitle={}\n",
                times[ch.start],
                times[ch.end],
                escape(&ch.title)
            ));
        }
        std::fs::write(&meta_path, meta)?;
        let output = dir.join("audiobook.m4b");
        let mut cmd = std::process::Command::new("ffmpeg");
        cmd.args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "s16le",
            "-ar",
            "24000",
            "-ac",
            "1",
            "-i",
        ])
        .arg(&wav_path)
        .args(["-f", "ffmetadata", "-i"])
        .arg(&meta_path);
        if b.has_cover {
            cmd.arg("-i").arg(b.folder.join("cover.jpg")).args([
                "-map",
                "0:a",
                "-map",
                "2:v",
                "-c:v",
                "copy",
                "-disposition:v:0",
                "attached_pic",
            ]);
        } else {
            cmd.args(["-map", "0:a"]);
        }
        let result = cmd
            .args([
                "-map_metadata",
                "1",
                "-map_chapters",
                "1",
                "-c:a",
                "aac",
                "-b:a",
                "96k",
                "-movflags",
                "+faststart",
            ])
            .arg(&output)
            .output()
            .context("M4B export requires ffmpeg (included in Docker)")?;
        anyhow::ensure!(
            result.status.success(),
            "Export failed: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        std::fs::remove_file(wav_path)?;
        std::fs::remove_file(meta_path)?;
        Ok(output)
    }
}
pub fn trim_cache(c: &Config, incoming: u64) -> Result<()> {
    let limit = c.cache_gb.max(1) * 1024 * 1024 * 1024;
    anyhow::ensure!(
        incoming <= limit,
        "A single audio passage exceeds the cache limit"
    );
    let mut files = Vec::new();
    let mut total = incoming;
    for e in std::fs::read_dir(&c.cache)? {
        let e = e?;
        if e.path().extension() == Some(std::ffi::OsStr::new("wav")) {
            let m = e.metadata()?;
            total += m.len();
            files.push((m.modified()?, m.len(), e.path()));
        }
    }
    files.sort_by_key(|f| f.0);
    for (_, size, path) in files {
        if total <= limit {
            break;
        }
        if std::fs::remove_file(path).is_ok() {
            total -= size;
        }
    }
    Ok(())
}
pub fn narrate_ordered(
    doc: &Document,
    mut send: impl FnMut(&Sentence) -> Result<()>,
) -> Result<()> {
    for sentence in &doc.sentences {
        send(sentence)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    #[test]
    fn sample_epub_is_narrated_once_in_spine_order() {
        let temp = std::env::current_dir().unwrap().join("checks");
        std::fs::create_dir_all(&temp).unwrap();
        let path = temp.join(format!("shelf-{}.epub", uuid::Uuid::new_v4()));
        let mut z = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        let entries = [
            (
                "META-INF/container.xml",
                r#"<container><rootfiles><rootfile full-path="OEBPS/book.opf"/></rootfiles></container>"#,
            ),
            (
                "OEBPS/book.opf",
                r#"<package><manifest><item id="two" href="two.xhtml"/><item id="one" href="one.xhtml"/><item id="nav" href="nav.xhtml" properties="nav"/></manifest><spine><itemref idref="nav"/><itemref idref="one"/><itemref idref="two"/></spine></package>"#,
            ),
            (
                "OEBPS/one.xhtml",
                r#"<html xmlns:epub="http://www.idpf.org/2007/ops"><head><title>One</title></head><body><nav>Skip navigation.</nav><p>Dr. Hart paid $12.50 on Jan. 3, 2025. J. R. Smith read chapter IV.</p><span epub:type="pagebreak">42</span><aside epub:type="footnote"><p>A footnote.</p></aside><p>The same sentence. The same sentence.</p></body></html>"#,
            ),
            (
                "OEBPS/two.xhtml",
                r#"<html><body><p>Then she paid £20. This is the last sentence!</p></body></html>"#,
            ),
        ];
        for (name, body) in entries {
            z.start_file(name, zip::write::FileOptions::default())
                .unwrap();
            z.write_all(body.as_bytes()).unwrap();
        }
        z.finish().unwrap();
        let d = crate::text::epub(&path, false).unwrap();
        let mut received = Vec::new();
        narrate_ordered(&d, |s| {
            received.push(s.text.clone());
            Ok(())
        })
        .unwrap();
        assert_eq!(
            received,
            vec![
                "Dr. Hart paid $12.50 on Jan. 3, 2025.",
                "J. R. Smith read chapter IV.",
                "The same sentence.",
                "The same sentence.",
                "Then she paid £20.",
                "This is the last sentence!"
            ]
        );
        assert_ne!(d.sentences[2].anchor, d.sentences[3].anchor);
        let with = crate::text::epub(&path, true).unwrap();
        assert_eq!(with.sentences.len(), 7);
        assert_eq!(with.sentences[3].anchor, d.sentences[2].anchor);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn dictionary_does_not_cascade() {
        let p = vec![
            Pronunciation {
                id: "1".into(),
                book: 0,
                word: "Ada".into(),
                spoken: "Ayda".into(),
            },
            Pronunciation {
                id: "2".into(),
                book: 0,
                word: "Ayda".into(),
                spoken: "Wrong".into(),
            },
        ];
        assert_eq!(pronounce("Ada met Adaline.", &p), "Ayda met Adaline.");
    }
    #[test]
    fn links_require_same_origin() {
        assert!(
            library::link_id("https://books.local", "https://books.local.evil/book/2").is_err()
        );
        assert_eq!(
            library::link_id(
                "https://books.local",
                "https://books.local/#book_id=42&library_id=main"
            )
            .unwrap(),
            42
        );
        assert!(library::link_id("https://books.local", "http://books.local/book/2").is_err());
    }
}
