//! The admin interface, as built by Vite into `dist`.

use std::borrow::Cow;

use rust_embed::{Embed, EmbeddedFile};

#[derive(Embed)]
#[folder = "dist/"]
#[exclude = ".gitkeep"]
struct Files;

/// Page every address of the interface starts with.
const PAGE: &str = "index.html";

pub struct Asset {
    pub content: Cow<'static, [u8]>,
    pub media_type: String,
    /// Changes with the content.
    pub etag: String,
    /// The name contains a hash of the content, so it never changes.
    pub is_immutable: bool,
}

fn asset(path: &str, file: EmbeddedFile) -> Asset {
    let hash = file.metadata.sha256_hash();
    Asset {
        etag: hash[..16].iter().map(|byte| format!("{byte:02x}")).collect(),
        media_type: file.metadata.mimetype().to_owned(),
        is_immutable: path.starts_with("assets/"),
        content: file.data,
    }
}

/// A file of the interface, by its path without the leading slash.
pub fn file(path: &str) -> Option<Asset> {
    Files::get(path).filter(|_| path != PAGE).map(|file| asset(path, file))
}

/// Missing if the frontend has not been built before the server.
pub fn page() -> Option<Asset> {
    Files::get(PAGE).map(|file| asset(PAGE, file))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_files_of_the_interface_are_served() {
        assert!(file("missing.js").is_none());
        // Keeps the folder in git, and is not part of the interface.
        assert!(file(".gitkeep").is_none());
        assert!(file("../Cargo.toml").is_none(), "outside the folder");
        assert!(file(PAGE).is_none(), "only as the page");
    }
}
