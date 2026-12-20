//! Checks uploaded images, videos and HTML5 archives, and takes the archives apart.
//!
//! Rules for archives from Revive's `Html5ZipManager` and its parsers.

use std::collections::HashSet;
use std::io::{Cursor, Read};
use std::path::Path;
use std::sync::{Arc, LazyLock};

use chrono::Utc;
use futures_util::{StreamExt, TryStreamExt, stream};
use quick_xml::events::Event;
use regex::Regex;
use reoxide_entity::upload;
use sea_orm::sea_query::OnConflict;
use sea_orm::{ActiveValue::Set, ConnectionTrait, EntityTrait};
use sha2::{Digest, Sha256};
use tokio::sync::{Semaphore, SemaphorePermit};

use crate::storage::Storage;

pub const MAX_IMAGE: usize = 20 * 1024 * 1024;
pub const MAX_ARCHIVE: usize = 100 * 1024 * 1024;
pub const MAX_VIDEO: usize = 100 * 1024 * 1024;
const MAX_UNPACKED: u64 = 100 * 1024 * 1024;
const MAX_ENTRIES: usize = 1000;
const STORED_AT_ONCE: usize = 16;

/// Uploads are held in memory until they are stored, so there are only a few at a time.
static WORKING: Semaphore = Semaphore::const_new(4);
/// Begins the entry of each file in the directory of an archive.
const ENTRY_SIGNATURE: &[u8] = b"PK\x01\x02";

const EXTENSIONS: [&str; 21] = [
    "html", "js", "css", "png", "jpg", "jpeg", "gif", "mp4", "mov", "webm", "webp", "mp3", "ogg",
    "woff", "woff2", "eot", "svg", "json", "xml", "txt", "md",
];
/// Left over from the computer the archive was made on.
const IGNORED: [&str; 2] = ["ds_store", "ini"];

#[derive(Debug)]
pub struct Upload {
    /// What a banner stores: the file, or the directory of an archive.
    pub path: String,
    /// Width and height, if they could be found out.
    pub size: Option<(i32, i32)>,
    files: Vec<StoredFile>,
    _permit: Option<Permit>,
}

/// Shared by all files of a request. If each waited for its own, requests could wait for each other.
pub type Permit = Arc<SemaphorePermit<'static>>;

/// A file as it was sent.
pub struct Received {
    pub content: Vec<u8>,
    pub permit: Permit,
}

/// Waits until there is room for the files of a request. Ask before reading them.
pub async fn admit() -> anyhow::Result<Permit> {
    Ok(Arc::new(WORKING.acquire().await?))
}

#[derive(Debug, Clone)]
struct StoredFile {
    path: String,
    content_type: String,
    content: Vec<u8>,
}

/// Runs a check away from the threads that serve ads.
pub async fn check(
    Received { content, permit }: Received,
    check: fn(Vec<u8>) -> Result<Upload, String>,
) -> anyhow::Result<Result<Upload, String>> {
    let checked = tokio::task::spawn_blocking(move || check(content)).await?;
    Ok(checked.map(|upload| Upload { _permit: Some(permit), ..upload }))
}

impl Upload {
    /// Returns what the banner stores.
    pub async fn store(
        self,
        db: &impl ConnectionTrait,
        storage: &Storage,
    ) -> anyhow::Result<String> {
        // Before the files, so that none is left over if this fails half way. The same path means
        // the same content. A new date keeps it from being cleaned up before the banner that uses
        // it is stored.
        let row = upload::ActiveModel {
            path: Set(self.path.clone()),
            unused_since: Set(Some(Utc::now())),
        };
        let mut known = OnConflict::column(upload::Column::Path);
        known.update_column(upload::Column::UnusedSince);
        upload::Entity::insert(row).on_conflict(known).exec_without_returning(db).await?;
        stream::iter(self.files)
            .map(|file| async move {
                storage.put(&file.path, file.content_type, file.content).await
            })
            .buffer_unordered(STORED_AT_ONCE)
            .try_collect::<()>()
            .await?;
        Ok(self.path)
    }
}

fn hash(parts: &[&[u8]]) -> String {
    let mut digest = Sha256::new();
    for part in parts {
        // With its length, so that moving a byte from one part to the next changes the result.
        digest.update(part.len().to_le_bytes());
        digest.update(part);
    }
    digest.finalize().iter().take(16).map(|byte| format!("{byte:02x}")).collect()
}

pub fn image(content: Vec<u8>) -> Result<Upload, String> {
    const UNKNOWN: &str = "Only PNG, GIF, JPEG, WebP, AVIF and SVG images can be used";
    if content.len() > MAX_IMAGE {
        return Err("The image exceeds the allowed size".into());
    }
    // Goes by the content. The name of a file says nothing about what is in it.
    let (extension, content_type, size) = match infer::get(&content).map(|kind| kind.mime_type()) {
        Some(kind @ ("image/png" | "image/gif" | "image/jpeg" | "image/webp" | "image/avif")) => {
            let size = imagesize::blob_size(&content).ok();
            let size = size.and_then(|size| {
                Some((i32::try_from(size.width).ok()?, i32::try_from(size.height).ok()?))
            });
            if size.is_none() {
                return Err("The image is damaged".into());
            }
            let extension = kind.trim_start_matches("image/").replace("jpeg", "jpg");
            (extension, kind, size)
        }
        _ => {
            let text = std::str::from_utf8(&content).map_err(|_| UNKNOWN)?;
            let size = svg_size(text).ok_or(UNKNOWN)?;
            ("svg".to_owned(), "image/svg+xml", size)
        }
    };
    Ok(single(content, &extension, content_type, size))
}

pub fn video(content: Vec<u8>) -> Result<Upload, String> {
    if content.len() > MAX_VIDEO {
        return Err("The video exceeds the allowed size".into());
    }
    let (extension, content_type) = match infer::get(&content).map(|kind| kind.mime_type()) {
        // The second is what Apple calls it.
        Some("video/mp4" | "video/x-m4v") => ("mp4", "video/mp4"),
        Some("video/webm") => ("webm", "video/webm"),
        _ => return Err("Only MP4 and WebM videos can be used".into()),
    };
    Ok(single(content, extension, content_type, None))
}

fn single(
    content: Vec<u8>,
    extension: &str,
    content_type: &str,
    size: Option<(i32, i32)>,
) -> Upload {
    let path = format!("{}.{extension}", hash(&[&content]));
    let file = StoredFile { path: path.clone(), content_type: content_type.into(), content };
    Upload { path, size, files: vec![file], _permit: None }
}

/// Size of a drawing, if it has one. `None` if the text is no drawing.
fn svg_size(text: &str) -> Option<Option<(i32, i32)>> {
    let mut reader = quick_xml::Reader::from_str(text);
    let root = loop {
        match reader.read_event().ok()? {
            Event::Start(tag) | Event::Empty(tag) => break tag.into_owned(),
            Event::Eof => return None,
            _ => {}
        }
    };
    if root.local_name().as_ref() != "svg" {
        return None;
    }
    let attribute = |name: &str| {
        let value = root.try_get_attribute(name).ok()??;
        Some(value.value.to_string())
    };
    let length = |value: String| value.trim().trim_end_matches("px").trim().parse::<f64>().ok();
    let explicit = attribute("width").and_then(length).zip(attribute("height").and_then(length));
    let view_box = || {
        let values = attribute("viewBox")?;
        let values: Vec<f64> = values
            .split([' ', ','])
            .filter(|value| !value.is_empty())
            .map_while(|value| value.parse().ok())
            .collect();
        (values.len() == 4).then(|| (values[2], values[3]))
    };
    let (width, height) = explicit.or_else(view_box).unwrap_or_default();
    let is_usable = |length: f64| (1.0..100_000.0).contains(&length);
    let size = (is_usable(width) && is_usable(height))
        .then(|| (width.round() as i32, height.round() as i32));
    Some(size)
}

fn extension(name: &str) -> String {
    let name = name.rsplit('/').next().unwrap_or(name);
    name.rsplit_once('.').map_or("", |(_, extension)| extension).to_lowercase()
}

pub fn html5(sent: Vec<u8>) -> Result<Upload, String> {
    static SCRIPTS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\.(php\d*|phtml?|pht|phar|phps|f?cgi|pl|py|shtml?)(\.|$)").unwrap()
    });
    const INVALID: &str = "Invalid HTML5 ZIP archive";
    const TOO_LARGE: &str = "The HTML5 ZIP archive exceeds the allowed size";
    if sent.len() > MAX_ARCHIVE {
        return Err(TOO_LARGE.into());
    }
    // Before the directory is read, which takes far more memory than the archive itself.
    let entries = sent.windows(ENTRY_SIGNATURE.len()).filter(|bytes| *bytes == ENTRY_SIGNATURE);
    if entries.count() > MAX_ENTRIES {
        return Err("The HTML5 ZIP archive contains too many files".into());
    }
    let mut archive = zip::ZipArchive::new(Cursor::new(sent.as_slice())).map_err(|_| INVALID)?;
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    let mut left = MAX_UNPACKED;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(|_| INVALID)?;
        // Paths that lead out of the archive have no safe name.
        let path = entry.enclosed_name().ok_or(INVALID)?;
        if entry.is_dir() || path.starts_with("__MACOSX") {
            continue;
        }
        let path = path.to_str().ok_or(INVALID)?.to_owned();
        let name = Path::new(&path).file_name().and_then(|name| name.to_str()).unwrap_or(&path);
        let extension = extension(&path);
        if IGNORED.contains(&extension.as_str()) {
            continue;
        }
        if !EXTENSIONS.contains(&extension.as_str()) || SCRIPTS.is_match(name) {
            return Err(format!("Invalid file type: {name}"));
        }
        // The size an archive claims may be wrong, so only what is read counts.
        let mut unpacked = Vec::new();
        let read = entry.by_ref().take(left + 1).read_to_end(&mut unpacked);
        let read = read.map_err(|_| INVALID)? as u64;
        left = left.checked_sub(read).ok_or(TOO_LARGE)?;
        entries.push((path, unpacked));
    }

    let base = main_page(&entries)?;
    let (folder, _) = base.rsplit_once('/').map_or(("", ""), |(folder, name)| (folder, name));
    let prefix = if folder.is_empty() { String::new() } else { format!("{folder}/") };
    let (mut size, mut directory) = (None, String::new());
    let mut files: Vec<StoredFile> = Vec::new();
    for (path, content) in entries {
        let Some(inner) = path.strip_prefix(&prefix) else { continue };
        let is_main = path == base;
        let (inner, content) = if is_main {
            let page = String::from_utf8_lossy(&content);
            size = page_size(&page);
            let page = with_click_tag(&page).into_bytes();
            // The page is part of it, as another version of this program may change it otherwise.
            directory = hash(&[&sent, &page]);
            ("index.html".to_owned(), page)
        } else {
            (inner.to_owned(), content)
        };
        let content_type = match extension(&inner).as_str() {
            "html" => "text/html; charset=utf-8".to_owned(),
            _ => mime_guess::from_path(&inner).first_or_octet_stream().to_string(),
        };
        files.push(StoredFile { path: inner, content_type, content });
    }
    // S3 reads a plus sign in an address as a space, but browsers send it as it is.
    let names: HashSet<String> = files.iter().map(|file| file.path.clone()).collect();
    let with_plus = files.iter().filter(|file| file.path.contains('+'));
    let spelled_out =
        with_plus.map(|file| StoredFile { path: file.path.replace('+', " "), ..file.clone() });
    let spelled_out: Vec<_> = spelled_out.filter(|file| !names.contains(&file.path)).collect();
    files.extend(spelled_out);
    for file in &mut files {
        file.path = format!("{directory}/{}", file.path);
    }
    Ok(Upload { path: directory, size, files, _permit: None })
}

/// Path of the page to show: the only `index.html`, or the only page there is.
fn main_page(entries: &[(String, Vec<u8>)]) -> Result<String, String> {
    let pages = || entries.iter().map(|(path, _)| path).filter(|path| extension(path) == "html");
    let indexes: Vec<_> = pages()
        .filter(|path| path.rsplit('/').next().is_some_and(|name| name == "index.html"))
        .collect();
    match (indexes.as_slice(), pages().count()) {
        ([index], _) => Ok((*index).clone()),
        ([], 1) => Ok(pages().next().cloned().unwrap_or_default()),
        ([], 0) => Err("No '*.html' file found".into()),
        ([], _) => Err("Multiple '*.html' files found, please rename the main one to \
                        'index.html'"
            .into()),
        _ => Err("Multiple 'index.html' files found".into()),
    }
}

fn page_size(page: &str) -> Option<(i32, i32)> {
    static META: LazyLock<Regex> = LazyLock::new(|| {
        let quote = r#"["']"#;
        let pattern = format!(
            r"(?i)<meta\s+name={quote}ad\.size{quote}\s+content={quote}width=(\d+),\s*height=(\d+){quote}"
        );
        Regex::new(&pattern).unwrap()
    });
    static EDGE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?s)AdobeEdge\.loadComposition\([^{]+\{.*width:\s*"(\d+)px".*height:\s*"(\d+)px""#,
        )
        .unwrap()
    });
    static CANVAS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?i)<canvas\s[^>]*\bid=["']canvas["'][^>]*>"#).unwrap());
    static WIDTH: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?i)\swidth=["'](\d+)["']"#).unwrap());
    static HEIGHT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?i)\sheight=["'](\d+)["']"#).unwrap());

    let pair = |pattern: &Regex| {
        let found = pattern.captures(page)?;
        Some((found[1].parse().ok()?, found[2].parse().ok()?))
    };
    let animate = || {
        if !page.contains("Adobe_Animate_CC") {
            return None;
        }
        let canvas = CANVAS.find(page)?.as_str();
        let length = |pattern: &Regex| pattern.captures(canvas)?[1].parse().ok();
        Some((length(&WIDTH)?, length(&HEIGHT)?))
    };
    pair(&META)
        .or_else(animate)
        .or_else(|| pair(&EDGE))
        .filter(|(width, height): &(i32, i32)| *width > 0 && *height > 0)
}

/// Lets the ad server set the destination of the page through `clickTag` in its address.
fn with_click_tag(page: &str) -> String {
    static HEAD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<head(?:\s[^>]*)?>(.*?)</head>").unwrap());
    static VARIABLE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)\bvar\s+(clickTag)\s*=\s*("[^"]*"|'[^']*')\s*;"#).unwrap()
    });
    const LOOKUP: &str = "<script>function reoxideParameter(name,fallback){\
        var value=new URLSearchParams(location.search).get(name);\
        return /^https?:/i.test(value||'')?value:fallback}</script>";
    let Some(head) = HEAD.captures(page).and_then(|found| found.get(1)) else {
        return page.to_owned();
    };
    if !VARIABLE.is_match(head.as_str()) {
        return page.to_owned();
    }
    let changed = VARIABLE.replace_all(head.as_str(), "var $1 = reoxideParameter('clickTag', $2);");
    format!("{}{LOOKUP}{changed}{}", &page[..head.start()], &page[head.end()..])
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    const PAGE: &str = "<html><head><meta name=\"ad.size\" content=\"width=300,height=250\">\
        <script>var clickTag = \"https://example.test/\";</script></head><body></body></html>";

    fn archive(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, content) in files {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(content).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn paths(upload: &Upload) -> Vec<&str> {
        let prefix = format!("{}/", upload.path);
        upload.files.iter().map(|file| file.path.strip_prefix(&prefix).unwrap()).collect()
    }

    #[test]
    fn archives_are_unpacked_from_the_folder_of_the_page() {
        for folder in ["", "creative/"] {
            let upload = html5(archive(&[
                (&format!("{folder}index.html"), PAGE.as_bytes()),
                (&format!("{folder}assets/banner.png"), b"binary\0data\xff"),
                (&format!("{folder}.DS_Store"), b"ignored"),
                ("__MACOSX/._index.php", b"ignored"),
            ]))
            .unwrap();
            assert_eq!(upload.size, Some((300, 250)));
            assert_eq!(paths(&upload), ["index.html", "assets/banner.png"]);
            assert_eq!(upload.files[1].content, b"binary\0data\xff");
            assert_eq!(upload.files[1].content_type, "image/png");
            let page = std::str::from_utf8(&upload.files[0].content).unwrap();
            let tag = "var clickTag = reoxideParameter('clickTag', \"https://example.test/\");";
            assert!(page.contains(tag), "{page}");
        }
    }

    #[test]
    fn an_address_belongs_to_what_is_stored() {
        let sent = archive(&[("index.html", PAGE.as_bytes())]);
        let upload = html5(sent.clone()).unwrap();
        let page = &upload.files[0].content;
        assert_ne!(page, PAGE.as_bytes(), "the page is changed before it is stored");
        assert_eq!(upload.path, hash(&[&sent, page]), "or old pages would stay in caches");
    }

    #[test]
    fn the_only_page_becomes_the_index() {
        let upload = html5(archive(&[("ad/banner.html", PAGE.as_bytes())])).unwrap();
        assert_eq!(paths(&upload), ["index.html"]);
        let error = |files: &[(&str, &[u8])]| html5(archive(files)).unwrap_err();
        assert!(error(&[("a/index.html", b""), ("b/index.html", b"")]).contains("'index.html'"));
        assert!(error(&[("a.html", b""), ("b.html", b"")]).contains("rename the main one"));
        assert!(error(&[("a.png", b"")]).starts_with("No "));
    }

    #[test]
    fn suspicious_archives_are_refused() {
        for name in [
            "code.php",
            "code.php.png",
            "nested/code.PHP5.js",
            "page.shtml.html",
            "run.exe",
            "noextension",
        ] {
            let error = html5(archive(&[("index.html", b""), (name, b"x")])).unwrap_err();
            assert!(error.starts_with("Invalid file type"), "{name}: {error}");
        }
        html5(archive(&[("index.html", b""), ("createjs-2015.11.26.min.js", b"")])).unwrap();
        assert!(html5(archive(&[("index.html", b""), ("../../up.js", b"")])).is_err());
        assert!(html5(b"not a zip".to_vec()).is_err());

        let names: Vec<String> = (0..1000).map(|index| format!("{index}.txt")).collect();
        let mut many: Vec<(&str, &[u8])> = vec![("index.html", b"")];
        many.extend(names.iter().map(|name| (name.as_str(), b"x".as_slice())));
        assert!(html5(archive(&many)).unwrap_err().contains("too many"));

        // A small archive that unpacks to far more.
        let zeros = vec![0; 60 * 1024 * 1024];
        let bomb = archive(&[("index.html", b""), ("a.txt", &zeros), ("b.txt", &zeros)]);
        assert!(bomb.len() < 1024 * 1024);
        assert!(html5(bomb).unwrap_err().contains("allowed size"));
    }

    #[test]
    fn folders_and_files_beside_the_page_are_left_out() {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        zip.add_directory("ad/", options).unwrap();
        for (name, content) in [("ad/index.html", PAGE), ("other/note.txt", "x")] {
            zip.start_file(name, options).unwrap();
            zip.write_all(content.as_bytes()).unwrap();
        }
        let upload = html5(zip.finish().unwrap().into_inner()).unwrap();
        assert_eq!(paths(&upload), ["index.html"]);
    }

    #[test]
    fn pages_without_a_click_tag_stay_as_they_are() {
        let page = "<html><head><title>Ad</title></head><body>Hi</body></html>";
        assert_eq!(with_click_tag(page), page);
        assert_eq!(with_click_tag("<body>no head</body>"), "<body>no head</body>");
        let upload = html5(archive(&[("index.html", page.as_bytes())])).unwrap();
        assert_eq!(upload.files[0].content, page.as_bytes());
        assert_eq!(upload.size, None);
    }

    #[test]
    fn sizes_of_nothing_are_no_sizes() {
        let page = "<meta name=\"ad.size\" content=\"width=0,height=250\">";
        assert_eq!(page_size(page), None);
    }

    #[test]
    fn files_beyond_the_limits_are_refused() {
        let error = image(vec![0; MAX_IMAGE + 1]).unwrap_err();
        assert_eq!(error, "The image exceeds the allowed size");
        let error = html5(vec![0; MAX_ARCHIVE + 1]).unwrap_err();
        assert_eq!(error, "The HTML5 ZIP archive exceeds the allowed size");
    }

    #[test]
    fn images_without_a_size_are_damaged() {
        // The signature of a PNG and nothing after it.
        let error = image(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec()).unwrap_err();
        assert_eq!(error, "The image is damaged");
    }

    #[test]
    fn sizes_are_found_in_pages_of_common_tools() {
        let animate = "<head><meta name=\"authoring-tool\" content=\"Adobe_Animate_CC\"></head>\
            <canvas id=\"canvas\" height=\"600\" width=\"300\"></canvas>";
        assert_eq!(page_size(animate), Some((300, 600)));
        let edge = "AdobeEdge.loadComposition('x', 'y', { width: \"728px\", height: \"90px\" })";
        assert_eq!(page_size(edge), Some((728, 90)));
        assert_eq!(page_size("<canvas id=\"canvas\" height=\"1\" width=\"1\">"), None);
    }

    #[test]
    fn images_are_known_by_their_content() {
        // The start of a GIF of 3 by 2 pixels.
        let gif = b"GIF89a\x03\x00\x02\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff;".to_vec();
        let upload = image(gif).unwrap();
        assert_eq!(upload.size, Some((3, 2)));
        assert!(upload.path.ends_with(".gif"));

        let drawing = |attributes: &str| {
            let text = format!("<?xml version=\"1.0\"?><svg xmlns=\"x\" {attributes}></svg>");
            image(text.into_bytes()).unwrap().size
        };
        assert_eq!(drawing("width=\"120px\" height=\"60\""), Some((120, 60)));
        assert_eq!(drawing("viewBox=\"0 0 24 12.2\""), Some((24, 12)));
        assert_eq!(drawing("width=\"100%\" height=\"100%\""), None);
        for other in ["<html></html>", "just text", "<?php echo 1; ?>", ""] {
            assert!(image(other.as_bytes().to_vec()).is_err(), "{other}");
        }
        assert!(image(b"MZ\x90\x00\x03\xff".to_vec()).is_err());
    }

    #[test]
    fn videos_are_known_by_their_content() {
        let mp4 = |brand: &str| [b"\0\0\0\x18ftyp", brand.as_bytes(), &[0; 12]].concat();
        for brand in ["isom", "iso5", "mp42", "avc1", "M4V "] {
            let upload = video(mp4(brand)).unwrap();
            assert!(upload.path.ends_with(".mp4"), "{brand}");
            assert_eq!(upload.files[0].content_type, "video/mp4");
        }
        let ebml = |kind: &str| {
            let length = 0x80 + kind.len() as u8;
            let start = [0x1a, 0x45, 0xdf, 0xa3, 0x93, 0x42, 0x82, length];
            [start.as_slice(), kind.as_bytes(), &[0; 300]].concat()
        };
        let upload = video(ebml("webm")).unwrap();
        assert!(upload.path.ends_with(".webm"));
        assert_eq!(upload.files[0].content_type, "video/webm");
        for other in [mp4("qt  "), ebml("matroska"), b"GIF89a\x03\x00".to_vec(), b"<html>".to_vec()]
        {
            assert!(video(other.clone()).unwrap_err().starts_with("Only MP4"), "{other:?}");
        }
        assert!(video(vec![0; MAX_VIDEO + 1]).unwrap_err().contains("allowed size"));
    }
}
