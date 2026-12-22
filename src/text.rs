use crate::{library::Book, store::Config};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{io::Read, path::Path};

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Sentence {
    pub anchor: String,
    pub text: String,
    pub chapter: usize,
    pub pause_ms: u32,
}
#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Chapter {
    pub title: String,
    pub start: usize,
    pub end: usize,
}
#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Document {
    pub chapters: Vec<Chapter>,
    pub sentences: Vec<Sentence>,
    pub warning: String,
}

pub fn sentences(text: &str) -> Vec<String> {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut out = Vec::new();
    let mut start = 0;
    for (n, (i, c)) in chars.iter().enumerate() {
        if !['.', '!', '?', '…'].contains(c) {
            continue;
        }
        let prev = n
            .checked_sub(1)
            .and_then(|j| chars.get(j))
            .map(|x| x.1)
            .unwrap_or(' ');
        let next = chars.get(n + 1).map(|x| x.1).unwrap_or(' ');
        if *c == '.' && ((prev.is_ascii_digit() && next.is_ascii_digit()) || next == '.') {
            continue;
        }
        let before = &text[start..*i];
        let word = before
            .split_whitespace()
            .last()
            .unwrap_or("")
            .trim_matches(|c: char| !c.is_alphanumeric() && c != '.')
            .to_lowercase();
        if *c == '.'
            && ([
                "mr", "mrs", "ms", "dr", "prof", "rev", "st", "jr", "sr", "vs", "e.g", "i.e",
                "fig", "no", "jan", "feb", "mar", "apr", "jun", "jul", "aug", "sep", "sept", "oct",
                "nov", "dec",
            ]
            .contains(&word.as_str())
                || (word.len() == 1 && prev.is_alphabetic())
                || (word.contains('.') && word.split('.').all(|p| p.len() == 1)))
        {
            continue;
        }
        let mut end = *i + c.len_utf8();
        let mut j = n + 1;
        while let Some((ix, ch)) = chars.get(j) {
            if ['"', '\'', '”', '’', ')', ']'].contains(ch) {
                end = *ix + ch.len_utf8();
                j += 1;
            } else {
                break;
            }
        }
        if let Some((_, ch)) = chars.get(j) {
            if !ch.is_whitespace() {
                continue;
            }
        }
        let part = text[start..end].trim();
        if !part.is_empty() {
            out.push(part.to_owned());
        }
        start = end;
    }
    if !text[start..].trim().is_empty() {
        out.push(text[start..].trim().to_owned());
    }
    out
}
fn zip_text(z: &mut zip::ZipArchive<std::fs::File>, name: &str) -> Result<String> {
    let f = z
        .by_name(name)
        .with_context(|| format!("EPUB resource missing: {name}"))?;
    anyhow::ensure!(
        f.size() < 32 * 1024 * 1024,
        "EPUB resource exceeds the 32 MB safety limit"
    );
    let mut s = String::new();
    f.take(32 * 1024 * 1024).read_to_string(&mut s)?;
    Ok(s)
}
fn resource(base: &str, href: &str) -> Result<String> {
    let base = url::Url::parse(&format!("https://epub.local/{base}"))?;
    let u = base.join(href)?;
    anyhow::ensure!(
        u.host_str() == Some("epub.local"),
        "External EPUB resources are not read"
    );
    // URL paths are percent encoded; EPUB ZIP paths are not.
    let path = u.path().trim_start_matches('/');
    let mut bytes = Vec::new();
    let b = path.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&path[i + 1..i + 3], 16) {
                bytes.push(v);
                i += 3;
                continue;
            }
        }
        bytes.push(b[i]);
        i += 1;
    }
    Ok(String::from_utf8(bytes)?)
}
fn excluded(n: roxmltree::Node, footnotes: bool) -> bool {
    let tag = n.tag_name().name();
    let role = n.attribute("role").unwrap_or("");
    let typ = n
        .attributes()
        .find(|a| a.name() == "type")
        .map(|a| a.value())
        .unwrap_or("");
    ["nav", "script", "style", "header", "footer"].contains(&tag)
        || n.attribute("hidden").is_some()
        || role == "doc-pagebreak"
        || role == "doc-noteref"
        || typ
            .split_whitespace()
            .any(|s| ["pagebreak", "toc", "landmarks", "noteref"].contains(&s))
        || (!footnotes
            && (role == "doc-footnote"
                || role == "doc-endnote"
                || typ.split_whitespace().any(|s| {
                    ["footnote", "endnote", "rearnote", "footnotes", "endnotes"].contains(&s)
                })))
}
fn text_of(n: roxmltree::Node, footnotes: bool, out: &mut String) {
    if n.is_text() {
        out.push_str(n.text().unwrap_or(""));
        return;
    }
    if excluded(n, footnotes) {
        return;
    }
    if n.tag_name().name() == "br" {
        out.push(' ');
    }
    for c in n.children() {
        text_of(c, footnotes, out);
    }
    if ["td", "th", "tr", "p", "li"].contains(&n.tag_name().name()) {
        out.push(' ');
    }
}
fn blocks(n: roxmltree::Node, footnotes: bool, out: &mut Vec<(String, u32)>) {
    if excluded(n, footnotes) {
        return;
    }
    let tags = [
        "p",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
        "li",
        "blockquote",
        "pre",
        "dt",
        "dd",
    ];
    let tag = n.tag_name().name();
    if tag == "hr" {
        if let Some(b) = out.last_mut() {
            b.1 = 1000;
        }
        return;
    }
    let nested = n
        .children()
        .any(|c| c.is_element() && tags.contains(&c.tag_name().name()));
    if tags.contains(&tag) && !nested {
        let mut text = String::new();
        text_of(n, footnotes, &mut text);
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if !text.is_empty() {
            out.push((text, if tag.starts_with('h') { 650 } else { 350 }));
        }
        return;
    }
    // Preserve bare body/div text without reading nested blocks twice.
    let mut loose = String::new();
    for c in n.children() {
        if c.is_text() {
            loose.push_str(c.text().unwrap_or(""));
        } else if c.is_element() {
            let is_block = tags.contains(&c.tag_name().name())
                || ["div", "section", "article", "body", "hr"].contains(&c.tag_name().name());
            if is_block {
                if !loose.trim().is_empty() {
                    out.push((std::mem::take(&mut loose), 350));
                }
                blocks(c, footnotes, out);
            } else {
                text_of(c, footnotes, &mut loose);
            }
        }
    }
    if !loose.trim().is_empty() {
        out.push((loose, 350));
    }
}
pub fn epub(path: &Path, footnotes: bool) -> Result<Document> {
    let mut z = zip::ZipArchive::new(std::fs::File::open(path)?)
        .context("This is not a readable EPUB archive")?;
    if let Ok(xml) = zip_text(&mut z, "META-INF/encryption.xml") {
        let d = roxmltree::Document::parse(&xml)?;
        for n in d
            .descendants()
            .filter(|n| n.tag_name().name() == "EncryptionMethod")
        {
            let alg = n.attribute("Algorithm").unwrap_or("");
            anyhow::ensure!(["http://www.idpf.org/2008/embedding","http://ns.adobe.com/pdf/enc#RC"].contains(&alg),"This EPUB is DRM-protected. Shelf Reader cannot remove DRM. Use an unprotected copy.");
        }
    }
    let container = zip_text(&mut z, "META-INF/container.xml")?;
    let cd = roxmltree::Document::parse(&container)?;
    let opf = cd
        .descendants()
        .find(|n| n.tag_name().name() == "rootfile")
        .and_then(|n| n.attribute("full-path"))
        .context("EPUB package not found")?;
    let package = zip_text(&mut z, opf)?;
    let pd = roxmltree::Document::parse(&package)?;
    let mut doc = Document {
        chapters: vec![],
        sentences: vec![],
        warning: String::new(),
    };
    for item in pd.descendants().filter(|n| {
        n.tag_name().name() == "itemref" && (n.attribute("linear") != Some("no") || footnotes)
    }) {
        let id = item.attribute("idref").context("Invalid EPUB spine")?;
        let m = pd
            .descendants()
            .find(|n| n.tag_name().name() == "item" && n.attribute("id") == Some(id))
            .context("Missing spine resource")?;
        if m.attribute("properties")
            .unwrap_or("")
            .split_whitespace()
            .any(|p| p == "nav")
        {
            continue;
        }
        let href = resource(opf, m.attribute("href").context("Missing chapter address")?)?;
        let source = zip_text(&mut z, &href)?.replace("&nbsp;", "&#160;");
        let xd = roxmltree::Document::parse(&source).with_context(|| {
            format!("Chapter {href} has invalid XHTML; repair it with Calibre's Edit book tool")
        })?;
        let body = xd
            .descendants()
            .find(|n| n.tag_name().name() == "body")
            .context("Chapter has no body")?;
        if item.attribute("linear") == Some("no")
            && !body.descendants().any(|n| {
                n.attribute("role")
                    .is_some_and(|r| ["doc-footnote", "doc-endnote"].contains(&r))
                    || n.attributes().any(|a| {
                        a.name() == "type"
                            && a.value().split_whitespace().any(|t| {
                                ["footnote", "endnote", "rearnote", "footnotes", "endnotes"]
                                    .contains(&t)
                            })
                    })
            })
        {
            continue;
        }
        let mut bb = vec![];
        blocks(body, footnotes, &mut bb);
        let chapter = doc.chapters.len();
        let start = doc.sentences.len();
        let title = xd
            .descendants()
            .find(|n| ["h1", "h2", "title"].contains(&n.tag_name().name()))
            .map(|n| {
                let mut t = String::new();
                text_of(n, true, &mut t);
                t
            })
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("Chapter {}", chapter + 1));
        let mut occurrences = std::collections::HashMap::<String, usize>::new();
        for (block, pause) in bb {
            let pieces = sentences(&block);
            let count = pieces.len();
            for (i, text) in pieces.into_iter().enumerate() {
                let occurrence = occurrences.entry(text.clone()).or_default();
                let anchor = hex::encode(Sha256::digest(
                    format!("{href}\0{text}\0{occurrence}").as_bytes(),
                ));
                *occurrence += 1;
                doc.sentences.push(Sentence {
                    anchor,
                    text,
                    chapter,
                    pause_ms: if i + 1 == count { pause } else { 100 },
                });
            }
        }
        if doc.sentences.len() > start {
            doc.sentences.last_mut().unwrap().pause_ms = 1000;
            doc.chapters.push(Chapter {
                title,
                start,
                end: doc.sentences.len(),
            });
        }
    }
    anyhow::ensure!(
        !doc.sentences.is_empty(),
        "No readable text found. Scanned or image-only books need OCR before narration."
    );
    Ok(doc)
}
pub fn load(c: &Config, b: &Book, footnotes: bool) -> Result<Document> {
    if !c.library.is_empty() && b.id > 0 {
        crate::library::safe_join(Path::new(&c.library), &b.file)?;
    }
    let ext = b
        .file
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    if ext == "epub" {
        return epub(&b.file, footnotes);
    }
    let converted = c.data.join("converted");
    std::fs::create_dir_all(&converted)?;
    if ext == "mobi" || ext == "azw3" {
        let stamp = std::fs::metadata(&b.file)?
            .modified()?
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs();
        let dest = converted.join(format!("{}-{stamp}.epub", b.id));
        if !dest.exists() {
            let r=std::process::Command::new("ebook-convert").arg(&b.file).arg(&dest).output().context("AZW3/MOBI conversion needs Calibre's ebook-convert, included in the Docker image")?;
            if !r.status.success() {
                let _ = std::fs::remove_file(&dest);
                anyhow::bail!("Calibre could not convert this book. It may be DRM-protected or damaged. DRM cannot be removed. {}",String::from_utf8_lossy(&r.stderr));
            }
        }
        return epub(&dest, footnotes);
    }
    if ext == "pdf" {
        let r = std::process::Command::new("pdftotext")
            .args(["-enc", "UTF-8", "-layout"])
            .arg(&b.file)
            .arg("-")
            .output()
            .context("PDF reading requires pdftotext, included in Docker")?;
        anyhow::ensure!(
            r.status.success(),
            "PDF cannot be read; it may be protected or damaged. DRM cannot be removed."
        );
        let raw = String::from_utf8(r.stdout)?;
        anyhow::ensure!(raw.chars().filter(|c|c.is_alphabetic()).count()>30,"This PDF appears scanned or image-only. Run OCR before importing; Shelf Reader does not guess missing text.");
        let pages: Vec<_> = raw
            .split('\u{c}')
            .filter(|p| !p.trim().is_empty())
            .collect();
        let mut edges = std::collections::HashMap::<String, usize>::new();
        for page in &pages {
            let lines: Vec<_> = page.lines().filter(|l| !l.trim().is_empty()).collect();
            for line in lines.iter().take(2).chain(lines.iter().rev().take(2)) {
                *edges.entry(line.trim().to_string()).or_default() += 1;
            }
        }
        let mut clean = String::new();
        for page in &pages {
            let lines: Vec<_> = page.lines().collect();
            for (i, line) in lines.iter().enumerate() {
                let t = line.trim();
                let edge = i < 3 || i + 3 >= lines.len();
                if edge
                    && ((!t.is_empty() && t.chars().all(|c| c.is_ascii_digit()))
                        || (pages.len() > 2
                            && edges.get(t).copied().unwrap_or(0) * 2 >= pages.len()))
                {
                    continue;
                }
                clean.push_str(line);
                clean.push('\n');
            }
            clean.push_str("\n\n");
        }
        let mut doc=Document{chapters:vec![],sentences:vec![],warning:"PDF reading order and header removal are heuristic. Review extracted text, especially columns, tables and footnotes, before generating the whole book.".into()};
        for (i, s) in sentences(&clean).into_iter().enumerate() {
            doc.sentences.push(Sentence {
                anchor: format!("pdf-{i}-{}", hex::encode(Sha256::digest(s.as_bytes()))),
                text: s,
                chapter: 0,
                pause_ms: 300,
            });
        }
        doc.chapters.push(Chapter {
            title: b.title.clone(),
            start: 0,
            end: doc.sentences.len(),
        });
        return Ok(doc);
    }
    anyhow::bail!("Unsupported book format. Add an EPUB, AZW3, MOBI or text-based PDF to Calibre.")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sentence_boundaries() {
        assert_eq!(
            sentences(
                "Dr. Smith paid $12.50 on Jan. 3, 2025. J. R. Hart read chapter IV. It cost £20!"
            ),
            vec![
                "Dr. Smith paid $12.50 on Jan. 3, 2025.",
                "J. R. Hart read chapter IV.",
                "It cost £20!"
            ]
        );
    }
    #[test]
    fn quotes_and_unicode() {
        assert_eq!(
            sentences("“Ready?” she asked. Café time! Last line"),
            vec!["“Ready?”", "she asked.", "Café time!", "Last line"]
        );
    }
    #[test]
    fn no_lost_text() {
        let s = "One sentence. Another sentence! The final sentence?";
        assert_eq!(sentences(s).join(" "), s);
    }
}
