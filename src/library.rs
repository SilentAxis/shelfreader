use crate::store::{Config, Store};
use anyhow::{Context, Result};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Serialize, Deserialize)]
pub struct Book {
    pub id: i64,
    pub title: String,
    pub author: String,
    pub series: String,
    pub tags: String,
    pub formats: String,
    #[serde(skip)]
    pub folder: PathBuf,
    #[serde(skip)]
    pub file: PathBuf,
    pub has_cover: bool,
}
pub fn safe_join(root: &Path, relative: &Path) -> Result<PathBuf> {
    let root = root
        .canonicalize()
        .context("Library folder does not exist")?;
    let path = root
        .join(relative)
        .canonicalize()
        .context("Book file is missing")?;
    anyhow::ensure!(path.starts_with(&root), "Book path is outside the library");
    Ok(path)
}
/// Joins a Calibre-relative folder onto the (already resolved) library root without
/// touching the disk, and refuses anything that could leave the library.
fn join_relative(root: &Path, relative: &str) -> Option<PathBuf> {
    let rel = Path::new(relative);
    let mut out = root.to_path_buf();
    for part in rel.components() {
        match part {
            std::path::Component::Normal(p) => out.push(p),
            std::path::Component::CurDir => {}
            _ => return None,
        }
    }
    Some(out)
}
fn calibre_books(config: &Config, only: Option<i64>) -> Result<Vec<Book>> {
    let mut out = Vec::new();
    if config.library.trim().is_empty() {
        return Ok(out);
    }
    let root = Path::new(config.library.trim());
    let db = Connection::open_with_flags(
        root.join("metadata.db"),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .context("Cannot read Calibre metadata.db. Choose your Calibre library folder.")?;
    db.busy_timeout(std::time::Duration::from_secs(5))?;
    let root = root.canonicalize().context("Library folder does not exist")?;
    // One pass per table, so the cost does not depend on how Calibre indexed the library.
    let joined = |sql: &str| -> Result<std::collections::HashMap<i64, String>> {
        let mut q = db.prepare(sql)?;
        let rows = q.query_map([only], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
        let mut map = std::collections::HashMap::new();
        for row in rows {
            let (book, text) = row?;
            map.insert(book, text);
        }
        Ok(map)
    };
    let authors = joined("SELECT l.book, group_concat(a.name, ', ') FROM books_authors_link l JOIN authors a ON a.id=l.author WHERE (?1 IS NULL OR l.book=?1) GROUP BY l.book")?;
    let series = joined("SELECT l.book, group_concat(s.name, ', ') FROM books_series_link l JOIN series s ON s.id=l.series WHERE (?1 IS NULL OR l.book=?1) GROUP BY l.book")?;
    let tags = joined("SELECT l.book, group_concat(t.name, ', ') FROM books_tags_link l JOIN tags t ON t.id=l.tag WHERE (?1 IS NULL OR l.book=?1) GROUP BY l.book")?;
    // book -> (all formats, file name of the preferred format)
    let mut files: std::collections::HashMap<i64, (Vec<String>, String, usize)> = Default::default();
    {
        let mut q = db.prepare("SELECT book, format, name FROM data WHERE (?1 IS NULL OR book=?1)")?;
        let rows = q.query_map([only], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
        })?;
        for row in rows {
            let (book, format, name) = row?;
            let rank = match format.to_uppercase().as_str() {
                "EPUB" => 0,
                "AZW3" => 1,
                "MOBI" => 2,
                "PDF" => 3,
                _ => 4,
            };
            let entry = files.entry(book).or_insert((Vec::new(), String::new(), usize::MAX));
            entry.0.push(format.to_uppercase());
            if rank < entry.2 {
                entry.1 = format!("{}.{}", name, format.to_lowercase());
                entry.2 = rank;
            }
        }
    }
    let mut q = db.prepare("SELECT id, title, path, COALESCE(has_cover,0) FROM books WHERE (?1 IS NULL OR id=?1) ORDER BY sort COLLATE NOCASE")?;
    let rows = q.query_map([only], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)? != 0,
        ))
    })?;
    for row in rows {
        let (id, title, folder, has_cover) = row?;
        // A single odd folder name must not stop the whole library from loading.
        let Some(folder) = join_relative(&root, &folder) else {
            continue;
        };
        let (formats, file) = files
            .remove(&id)
            .map(|(f, n, _)| (f.join(", "), n))
            .unwrap_or_default();
        out.push(Book {
            id,
            title,
            author: authors.get(&id).cloned().unwrap_or_else(|| "Unknown author".into()),
            series: series.get(&id).cloned().unwrap_or_default(),
            tags: tags.get(&id).cloned().unwrap_or_default(),
            formats,
            has_cover,
            file: folder.join(file),
            folder,
        });
    }
    Ok(out)
}
pub fn books(config: &Config, store: &Store) -> Result<Vec<Book>> {
    let mut out = calibre_books(config, None)?;
    imported(store, &mut out)?;
    Ok(out)
}
fn imported(store: &Store, out: &mut Vec<Book>) -> Result<()> {
    let db = store.0.lock().unwrap();
    let mut q = db.prepare("SELECT id,title,path FROM imports ORDER BY title")?;
    for row in q.query_map([], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    })? {
        let (id, title, path) = row?;
        let file = PathBuf::from(path);
        out.push(Book {
            id: -id,
            title,
            author: "Imported book".into(),
            series: String::new(),
            tags: String::new(),
            formats: file
                .extension()
                .unwrap_or_default()
                .to_string_lossy()
                .to_uppercase(),
            folder: file.parent().unwrap_or(Path::new(".")).into(),
            file,
            has_cover: false,
        });
    }
    Ok(())
}
/// Looks up one book without reading the whole library.
pub fn book(c: &Config, s: &Store, id: i64) -> Result<Book> {
    let mut found = if id > 0 { calibre_books(c, Some(id))? } else { Vec::new() };
    if found.is_empty() {
        imported(s, &mut found)?;
    }
    found.into_iter().find(|b| b.id == id).context("Book not found")
}
pub fn import(c: &Config, s: &Store, path: &Path) -> Result<()> {
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    anyhow::ensure!(
        ["epub", "azw3", "mobi", "pdf"].contains(&ext.as_str()),
        "Choose an EPUB, AZW3, MOBI or text-based PDF"
    );
    let dir = c.data.join("imports");
    std::fs::create_dir_all(&dir)?;
    let dest = dir.join(format!("{}.{}", uuid::Uuid::new_v4(), ext));
    std::fs::copy(path, &dest)?;
    let title = path.file_stem().unwrap_or_default().to_string_lossy();
    s.0.lock().unwrap().execute(
        "INSERT INTO imports(title,path) VALUES(?1,?2)",
        rusqlite::params![title, dest.canonicalize()?.to_string_lossy()],
    )?;
    Ok(())
}
pub fn link_id(configured: &str, input: &str) -> Result<i64> {
    let base = url::Url::parse(configured)
        .context("Configure your Calibre Content Server address first")?;
    let u = url::Url::parse(input.trim()).context("Paste a complete Calibre book URL")?;
    anyhow::ensure!(
        ["http", "https"].contains(&base.scheme())
            && u.origin() == base.origin()
            && u.username().is_empty()
            && u.password().is_none(),
        "Only links from your configured Calibre Content Server are accepted"
    );
    let prefix = base.path().trim_end_matches('/');
    anyhow::ensure!(
        prefix.is_empty() || u.path() == prefix || u.path().starts_with(&format!("{prefix}/")),
        "Link is outside the configured server path"
    );
    for (key, value) in u.query_pairs() {
        if key == "book_id" {
            return value.parse().context("Invalid book ID");
        }
    }
    let re = regex::Regex::new(r"(?:book_id=|book/|show/)(\d+)").unwrap();
    if let Some(m) = re.captures(u.fragment().unwrap_or("")) {
        return m[1].parse().context("Invalid book ID");
    }
    if let Some(m) = re.captures(u.path()) {
        return m[1].parse().context("Invalid book ID");
    }
    anyhow::bail!("No book ID found. Use Calibre's book details link.")
}
