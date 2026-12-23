use crate::{
    library,
    narration::{Engine, Narrator, Voice},
    server,
    store::{Config, Progress, Pronunciation, Store},
};
use anyhow::Result;
use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    io::Write,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tower::ServiceExt;

fn fixture() -> (Config, Store, PathBuf) {
    let root = std::env::current_dir()
        .unwrap()
        .join("checks")
        .join(uuid::Uuid::new_v4().to_string());
    let library = root.join("library");
    std::fs::create_dir_all(library.join("Author/Book (1)")).unwrap();
    let path = library.join("Author/Book (1)/Book.epub");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    for (name, content) in [
        (
            "META-INF/container.xml",
            r#"<container><rootfiles><rootfile full-path="book.opf"/></rootfiles></container>"#,
        ),
        (
            "book.opf",
            r#"<package><manifest><item id="one" href="one.xhtml"/><item id="two" href="two.xhtml"/></manifest><spine><itemref idref="one"/><itemref idref="two"/></spine></package>"#,
        ),
        (
            "one.xhtml",
            r#"<html><head><title>First chapter</title></head><body><p>Ada went outside. The sky was clear.</p></body></html>"#,
        ),
        (
            "two.xhtml",
            r#"<html><head><title>Second chapter</title></head><body><p>Her book was waiting.</p></body></html>"#,
        ),
    ] {
        zip.start_file(name, zip::write::FileOptions::default())
            .unwrap();
        zip.write_all(content.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
    let db = rusqlite::Connection::open(library.join("metadata.db")).unwrap();
    db.execute_batch("CREATE TABLE books(id INTEGER,title TEXT,sort TEXT,path TEXT,has_cover INTEGER DEFAULT 0); CREATE TABLE authors(id INTEGER,name TEXT);CREATE TABLE books_authors_link(book INTEGER,author INTEGER);CREATE TABLE series(id INTEGER,name TEXT);CREATE TABLE books_series_link(book INTEGER,series INTEGER);CREATE TABLE tags(id INTEGER,name TEXT);CREATE TABLE books_tags_link(book INTEGER,tag INTEGER);CREATE TABLE data(book INTEGER,format TEXT,name TEXT); INSERT INTO books(id,title,sort,path) VALUES(1,'A Quiet Day','A Quiet Day','Author/Book (1)');INSERT INTO authors VALUES(1,'Test Author');INSERT INTO books_authors_link VALUES(1,1);INSERT INTO series VALUES(1,'Quiet Stories');INSERT INTO books_series_link VALUES(1,1);INSERT INTO tags VALUES(1,'Fiction');INSERT INTO books_tags_link VALUES(1,1);INSERT INTO data VALUES(1,'EPUB','Book');").unwrap();
    drop(db);
    let c = Config {
        library: library.to_string_lossy().into(),
        content_server: "https://books.home".into(),
        data: root.join("data"),
        cache: root.join("cache"),
        ..Default::default()
    };
    let s = Store::open(&c).unwrap();
    (c, s, root)
}
#[derive(Default)]
struct RecordingEngine(Mutex<Vec<String>>);
impl Engine for RecordingEngine {
    fn voices(&self) -> Result<Vec<Voice>> {
        Ok(vec![])
    }
    fn synthesize(&self, text: &str, _voice: &str, _pause: u32) -> Result<Vec<u8>> {
        self.0.lock().unwrap().push(text.into());
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut w = hound::WavWriter::new(
                &mut cursor,
                hound::WavSpec {
                    channels: 1,
                    sample_rate: 24000,
                    bits_per_sample: 16,
                    sample_format: hound::SampleFormat::Int,
                },
            )?;
            for _ in 0..2400 {
                w.write_sample(0i16)?;
            }
            w.finalize()?;
        }
        Ok(cursor.into_inner())
    }
}
#[test]
fn calibre_and_original_ebook_are_never_modified() {
    let (c, s, _) = fixture();
    let db = std::fs::read(PathBuf::from(&c.library).join("metadata.db")).unwrap();
    let books = library::books(&c, &s).unwrap();
    assert_eq!(books[0].author, "Test Author");
    assert_eq!(books[0].series, "Quiet Stories");
    assert_eq!(books[0].tags, "Fiction");
    let before = std::fs::read(&books[0].file).unwrap();
    let n = Narrator::new(c.clone(), s.clone());
    assert_eq!(n.document(1, false).unwrap().sentences.len(), 3);
    s.save_progress(
        1,
        &Progress {
            sentence: 1,
            speed: 1.5,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(std::fs::read(&books[0].file).unwrap(), before);
    assert_eq!(
        std::fs::read(PathBuf::from(&c.library).join("metadata.db")).unwrap(),
        db
    );
}
#[test]
fn changed_pronunciation_regenerates_only_affected_audio() {
    let (c, s, _) = fixture();
    let engine = Arc::new(RecordingEngine::default());
    let mut n = Narrator::new(c, s.clone());
    n.engine = engine.clone();
    let a = n.book_clip(1, 0, "bf_emma", false).unwrap();
    let b = n.book_clip(1, 1, "bf_emma", false).unwrap();
    s.pronunciation(&Pronunciation {
        id: "ada".into(),
        book: 1,
        word: "Ada".into(),
        spoken: "Ayda".into(),
    })
    .unwrap();
    let a2 = n.book_clip(1, 0, "bf_emma", false).unwrap();
    let b2 = n.book_clip(1, 1, "bf_emma", false).unwrap();
    assert_ne!(a.key, a2.key);
    assert_eq!(b.key, b2.key);
    assert_eq!(
        *engine.0.lock().unwrap(),
        vec![
            "Ada went outside.",
            "The sky was clear.",
            "Ayda went outside."
        ]
    );
}
#[test]
fn dictionary_handles_punctuation_and_imported_book_overrides() {
    let (_c, s, _) = fixture();
    s.pronunciation(&Pronunciation {
        id: "global".into(),
        book: 0,
        word: "St.".into(),
        spoken: "Street".into(),
    })
    .unwrap();
    s.pronunciation(&Pronunciation {
        id: "local".into(),
        book: -1,
        word: "St.".into(),
        spoken: "Saint".into(),
    })
    .unwrap();
    let entries = s.dictionary(-1).unwrap();
    assert_eq!(
        crate::narration::pronounce("St. James waits.", &entries),
        "Saint James waits."
    );
}
#[test]
fn queue_pause_restart_and_resume_preserve_sentence_order() {
    let (c, s, _) = fixture();
    let engine = Arc::new(RecordingEngine::default());
    let mut n = Narrator::new(c.clone(), s.clone());
    n.engine = engine.clone();
    n.enqueue(1, "bf_emma", false).unwrap();
    n.work_once().unwrap();
    let mut j = s.jobs().unwrap().remove(0);
    assert_eq!(j.done, 1);
    j.status = "paused".into();
    s.job(&j).unwrap();
    assert!(!n.work_once().unwrap());
    let reopened = Store::open(&c).unwrap();
    let mut n = Narrator::new(c, reopened.clone());
    n.engine = engine.clone();
    j.status = "queued".into();
    reopened.job(&j).unwrap();
    n.work_once().unwrap();
    n.work_once().unwrap();
    assert!(!n.work_once().unwrap());
    assert_eq!(reopened.jobs().unwrap()[0].status, "complete");
    assert_eq!(
        *engine.0.lock().unwrap(),
        vec![
            "Ada went outside.",
            "The sky was clear.",
            "Her book was waiting."
        ]
    );
}
#[test]
fn export_contains_ordered_chapters() {
    if std::process::Command::new("ffmpeg")
        .arg("-version")
        .output()
        .is_err()
    {
        eprintln!("ffmpeg unavailable; M4B integration check skipped");
        return;
    }
    let (c, s, _) = fixture();
    let mut n = Narrator::new(c, s);
    n.engine = Arc::new(RecordingEngine::default());
    let path = n.export(1, "bf_emma", false).unwrap();
    let output = std::process::Command::new("ffprobe")
        .args(["-v", "error", "-show_chapters", "-of", "json"])
        .arg(path)
        .output()
        .unwrap();
    assert!(output.status.success());
    let j: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(j["chapters"][0]["tags"]["title"], "First chapter");
    assert_eq!(j["chapters"][1]["tags"]["title"], "Second chapter");
}

#[tokio::test]
async fn password_auth_and_cross_device_progress() {
    use argon2::{password_hash::SaltString, Argon2, PasswordHasher};
    let (c, s, _) = fixture();
    let hash = Argon2::default()
        .hash_password(
            b"a-strong-test-password",
            &SaltString::generate(&mut rand::rngs::OsRng),
        )
        .unwrap()
        .to_string();
    let state = server::AppState {
        config: c.clone(),
        store: s.clone(),
        narrator: Narrator::new(c, s.clone()),
        password_hash: hash,
        login_attempts: Default::default(),
    };
    let router = server::router(state);
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/books")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let login = |password: &str| {
        Request::builder()
            .uri("/api/login")
            .method("POST")
            .header("content-type", "application/json")
            .body(Body::from(json!({"password":password}).to_string()))
            .unwrap()
    };
    assert_eq!(
        router
            .clone()
            .oneshot(login("wrong"))
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let response = router
        .clone()
        .oneshot(login("a-strong-test-password"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let cookie = response.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let request = Request::builder()
        .uri("/api/books/1/progress")
        .method("PUT")
        .header("cookie", &cookie)
        .header("content-type", "application/json")
        .body(Body::from(
            json!({"sentence":1,"offset":2.5,"voice":"bm_george","speed":1.5,"footnotes":false})
                .to_string(),
        ))
        .unwrap();
    assert_eq!(
        router.clone().oneshot(request).await.unwrap().status(),
        StatusCode::OK
    );
    // A second login simulates another device with its own independent session.
    let second = router
        .clone()
        .oneshot(login("a-strong-test-password"))
        .await
        .unwrap();
    let cookie2 = second.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    assert_ne!(cookie, cookie2);
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/books/1/progress")
                .header("cookie", cookie2)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let body: Value =
        serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(body["sentence"], 1);
    assert_eq!(body["offset"], 2.5);
    assert_eq!(body["voice"], "bm_george");
    assert_eq!(body["speed"], 1.5);
    let csrf = Request::builder()
        .uri("/api/books/1/progress")
        .method("PUT")
        .header("host", "shelf.home")
        .header("origin", "https://unrelated.example")
        .header("cookie", &cookie)
        .header("content-type", "application/json")
        .body(Body::from("{}"))
        .unwrap();
    assert_eq!(
        router.clone().oneshot(csrf).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    assert!(
        s.0.lock()
            .unwrap()
            .query_row("SELECT token FROM sessions LIMIT 1", [], |r| r
                .get::<_, String>(0))
            .unwrap()
            .len()
            == 64
    );
    let raw = cookie.strip_prefix("shelf_session=").unwrap();
    let digest = hex::encode(Sha256::digest(raw.as_bytes()));
    assert!(
        s.0.lock()
            .unwrap()
            .query_row(
                "SELECT expires FROM sessions WHERE token=?1",
                [digest],
                |r| r.get::<_, i64>(0)
            )
            .unwrap()
            > 0
    );
}

#[tokio::test]
async fn audio_supports_byte_ranges_for_phones() {
    use argon2::{password_hash::SaltString, Argon2, PasswordHasher};
    let (c, s, _) = fixture();
    let key = "ab".repeat(32);
    let data: Vec<u8> = (0..=255u8).cycle().take(1000).collect();
    std::fs::create_dir_all(&c.cache).unwrap();
    std::fs::write(c.cache.join(format!("{key}.wav")), &data).unwrap();
    let hash = Argon2::default()
        .hash_password(b"a-strong-test-password", &SaltString::generate(&mut rand::rngs::OsRng))
        .unwrap()
        .to_string();
    let router = server::router(server::AppState {
        config: c.clone(),
        store: s.clone(),
        narrator: Narrator::new(c, s),
        password_hash: hash,
        login_attempts: Default::default(),
    });
    let login = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/login")
                .method("POST")
                .header("content-type", "application/json")
                .body(Body::from(json!({"password":"a-strong-test-password"}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let cookie = login.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string();
    let get = |range: Option<&str>| {
        let mut r = Request::builder().uri(format!("/api/audio/{key}")).header("cookie", &cookie);
        if let Some(v) = range {
            r = r.header("range", v);
        }
        router.clone().oneshot(r.body(Body::empty()).unwrap())
    };
    let whole = get(None).await.unwrap();
    assert_eq!(whole.status(), StatusCode::OK);
    assert_eq!(whole.headers()["accept-ranges"], "bytes");
    assert_eq!(whole.headers()["content-length"], "1000");
    // Safari first probes with "bytes=0-1".
    let probe = get(Some("bytes=0-1")).await.unwrap();
    assert_eq!(probe.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(probe.headers()["content-range"], "bytes 0-1/1000");
    let body = axum::body::to_bytes(probe.into_body(), usize::MAX).await.unwrap();
    assert_eq!(&body[..], &data[0..2]);
    let tail = get(Some("bytes=990-")).await.unwrap();
    assert_eq!(tail.headers()["content-range"], "bytes 990-999/1000");
    let last = get(Some("bytes=-4")).await.unwrap();
    assert_eq!(last.headers()["content-range"], "bytes 996-999/1000");
    let beyond = get(Some("bytes=5000-")).await.unwrap();
    assert_eq!(beyond.status(), StatusCode::RANGE_NOT_SATISFIABLE);
}
