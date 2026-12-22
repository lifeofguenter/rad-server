//! The admin interface, as built by Vite into `dist`.
#![cfg_attr(coverage_nightly, feature(coverage_attribute))]

use std::borrow::Cow;

use embedded::Files;
use rust_embed::EmbeddedFile;

/// In a release build the files are part of the program. A debug build reads them from `dist`.
// What the derive writes leaves a counter for coverage that stays at 0, even with every function it
// writes called. That is not our code, so it is left out of the measurement.
#[cfg_attr(coverage_nightly, coverage(off))]
mod embedded {
    #[derive(rust_embed::Embed)]
    #[folder = "dist/"]
    #[exclude = ".gitkeep"]
    pub struct Files;
}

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
