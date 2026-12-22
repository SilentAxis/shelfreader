use anyhow::Result;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub library: String,
    pub content_server: String,
    pub engine_url: String,
    pub data: PathBuf,
    pub cache: PathBuf,
    pub cache_gb: u64,
    pub port: u16,
    pub share_browser: bool,
    pub password_hash: String,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            library: String::new(),
            content_server: String::new(),
            engine_url: "http://127.0.0.1:8001".into(),
            data: "data".into(),
            cache: "cache".into(),
            cache_gb: 10,
            port: 8090,
            share_browser: false,
            password_hash: String::new(),
        }
    }
}
impl Config {
    pub fn load() -> Self {
        let mut c: Self = std::fs::read("settings.json")
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        for (k, v) in std::env::vars() {
            match k.as_str() {
                "CALIBRE_LIBRARY" => c.library = v,
                "CALIBRE_SERVER" => c.content_server = v,
                "TTS_URL" => c.engine_url = v,
                "APP_DATA" => c.data = v.into(),
                "AUDIO_CACHE" => c.cache = v.into(),
                "CACHE_GB" => c.cache_gb = v.parse().unwrap_or(10),
                "PORT" => c.port = v.parse().unwrap_or(8090),
                _ => {}
            }
        }
        c
    }
    pub fn save(&self) -> Result<()> {
        std::fs::write("settings.json", serde_json::to_vec_pretty(self)?)?;
        Ok(())
    }
}

#[derive(Clone)]
pub struct Store(pub Arc<Mutex<Connection>>);
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Progress {
    pub sentence: usize,
    pub offset: f64,
    pub voice: String,
    pub speed: f32,
    pub footnotes: bool,
    pub updated: i64,
}
impl Default for Progress {
    fn default() -> Self {
        Self {
            sentence: 0,
            offset: 0.0,
            voice: "bf_emma".into(),
            speed: 1.0,
            footnotes: false,
            updated: 0,
        }
    }
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Bookmark {
    pub id: String,
    pub book: i64,
    pub anchor: String,
    pub snippet: String,
    pub note: String,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Pronunciation {
    pub id: String,
    pub book: i64,
    pub word: String,
    pub spoken: String,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Job {
    pub book: i64,
    pub title: String,
    pub voice: String,
    pub footnotes: bool,
    pub status: String,
    pub done: usize,
    pub total: usize,
    pub error: String,
}
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}
impl Store {
    pub fn open(config: &Config) -> Result<Self> {
        std::fs::create_dir_all(&config.data)?;
        std::fs::create_dir_all(&config.cache)?;
        let db = Connection::open(config.data.join("shelf.sqlite"))?;
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA busy_timeout=5000;
            CREATE TABLE IF NOT EXISTS progress(book INTEGER PRIMARY KEY, value TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS bookmarks(id TEXT PRIMARY KEY, book INTEGER NOT NULL, value TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS dictionary(id TEXT PRIMARY KEY, book INTEGER NOT NULL, value TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS jobs(book INTEGER PRIMARY KEY, value TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS imports(id INTEGER PRIMARY KEY AUTOINCREMENT, title TEXT NOT NULL, path TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS sessions(token TEXT PRIMARY KEY, expires INTEGER NOT NULL);")?;
        Ok(Self(Arc::new(Mutex::new(db))))
    }
    pub fn progress(&self, book: i64) -> Progress {
        self.0
            .lock()
            .unwrap()
            .query_row("SELECT value FROM progress WHERE book=?1", [book], |r| {
                r.get::<_, String>(0)
            })
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }
    /// When each book was last listened to, read with a single query.
    pub fn updated_map(&self) -> std::collections::HashMap<i64, i64> {
        let db = self.0.lock().unwrap();
        let Ok(mut q) = db.prepare("SELECT book,value FROM progress") else {
            return Default::default();
        };
        let rows = q.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)));
        let mut out = std::collections::HashMap::new();
        if let Ok(rows) = rows {
            for (book, value) in rows.flatten() {
                let updated = serde_json::from_str::<Progress>(&value).map(|p| p.updated).unwrap_or(0);
                out.insert(book, updated);
            }
        }
        out
    }
    pub fn save_progress(&self, book: i64, p: &Progress) -> Result<()> {
        anyhow::ensure!(
            p.speed.is_finite()
                && (0.5..=3.0).contains(&p.speed)
                && p.offset.is_finite()
                && p.offset >= 0.0,
            "Invalid playback settings"
        );
        let mut p = p.clone();
        p.updated = now();
        self.0.lock().unwrap().execute("INSERT INTO progress VALUES(?1,?2) ON CONFLICT(book) DO UPDATE SET value=excluded.value", params![book, serde_json::to_string(&p)?])?;
        Ok(())
    }
    pub fn bookmarks(&self, book: Option<i64>) -> Result<Vec<Bookmark>> {
        let db = self.0.lock().unwrap();
        let mut q = db.prepare(
            "SELECT value FROM bookmarks WHERE (?1 IS NULL OR book=?1) ORDER BY rowid DESC",
        )?;
        let rows = q.query_map([book], |r| r.get::<_, String>(0))?;
        rows.map(|r| Ok(serde_json::from_str(&r?)?)).collect()
    }
    pub fn bookmark(&self, b: &Bookmark) -> Result<()> {
        self.0.lock().unwrap().execute("INSERT INTO bookmarks VALUES(?1,?2,?3) ON CONFLICT(id) DO UPDATE SET value=excluded.value",params![b.id,b.book,serde_json::to_string(b)?])?;
        Ok(())
    }
    pub fn delete_bookmark(&self, id: &str) -> Result<()> {
        self.0
            .lock()
            .unwrap()
            .execute("DELETE FROM bookmarks WHERE id=?1", [id])?;
        Ok(())
    }
    pub fn dictionary(&self, book: i64) -> Result<Vec<Pronunciation>> {
        let db = self.0.lock().unwrap();
        let mut q = db
            .prepare("SELECT value FROM dictionary WHERE book=0 OR book=?1 ORDER BY CASE WHEN book=0 THEN 0 ELSE 1 END, rowid")?;
        let rows = q.query_map([book], |r| r.get::<_, String>(0))?;
        rows.map(|r| Ok(serde_json::from_str(&r?)?)).collect()
    }
    pub fn pronunciation(&self, p: &Pronunciation) -> Result<()> {
        anyhow::ensure!(
            !p.word.trim().is_empty() && !p.spoken.trim().is_empty(),
            "Both pronunciation fields are required"
        );
        self.0.lock().unwrap().execute("INSERT INTO dictionary VALUES(?1,?2,?3) ON CONFLICT(id) DO UPDATE SET book=excluded.book,value=excluded.value",params![p.id,p.book,serde_json::to_string(p)?])?;
        Ok(())
    }
    pub fn delete_pronunciation(&self, id: &str) -> Result<()> {
        self.0
            .lock()
            .unwrap()
            .execute("DELETE FROM dictionary WHERE id=?1", [id])?;
        Ok(())
    }
    pub fn jobs(&self) -> Result<Vec<Job>> {
        let db = self.0.lock().unwrap();
        let mut q = db.prepare("SELECT value FROM jobs ORDER BY rowid DESC")?;
        let rows = q.query_map([], |r| r.get::<_, String>(0))?;
        rows.map(|r| Ok(serde_json::from_str(&r?)?)).collect()
    }
    pub fn job(&self, j: &Job) -> Result<()> {
        self.0.lock().unwrap().execute(
            "INSERT INTO jobs VALUES(?1,?2) ON CONFLICT(book) DO UPDATE SET value=excluded.value",
            params![j.book, serde_json::to_string(j)?],
        )?;
        Ok(())
    }
}
