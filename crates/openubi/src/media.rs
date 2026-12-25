// SPDX-License-Identifier: GPL-3.0-or-later
//! Pictures of games: loaded from Ubisoft's server while running, kept in
//! the cache folder, and decoded off the UI thread.

use iced::widget::image::Handle;
use image::imageops::FilterType;
use sha2::{Digest, Sha256};

/// How a picture is used, which decides the size it is kept in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Slot {
    Cover,
    Background,
}

impl Slot {
    fn size(self) -> (u32, u32) {
        match self {
            Slot::Cover => (360, 480),
            Slot::Background => (1600, 900),
        }
    }
}

pub fn cache_file(url: &str) -> Option<std::path::PathBuf> {
    let name: String = Sha256::digest(url).iter().take(16).map(|b| format!("{b:02x}")).collect();
    Some(dirs::cache_dir()?.join("openubi").join(name))
}

pub async fn load(url: String, slot: Slot) -> Option<Handle> {
    let file = cache_file(&url)?;
    let bytes = match std::fs::read(&file) {
        Ok(bytes) => bytes,
        Err(_) => {
            let bytes = fetch(&url).await?;
            std::fs::create_dir_all(file.parent()?).ok()?;
            let part = file.with_extension(format!("{}.part", std::process::id()));
            if std::fs::write(&part, &bytes).is_ok() {
                let _ = std::fs::rename(&part, &file);
            }
            bytes
        }
    };
    let decoded = tokio::task::spawn_blocking(move || decode(&bytes, slot)).await.ok()?;
    if decoded.is_none() {
        let _ = std::fs::remove_file(&file);
    }
    decoded
}

async fn fetch(url: &str) -> Option<Vec<u8>> {
    let client = reqwest::Client::builder().timeout(std::time::Duration::from_secs(30)).build().ok()?;
    let answer = client.get(url).send().await.ok()?.error_for_status().ok()?;
    if answer.content_length().is_some_and(|length| length > 30 << 20) {
        return None;
    }
    Some(answer.bytes().await.ok()?.to_vec())
}

pub fn decode(bytes: &[u8], slot: Slot) -> Option<Handle> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    reader.limits(limits);
    let picture = reader.decode().ok()?;
    let (width, height) = slot.size();
    let picture = if picture.width() > width && picture.height() > height {
        picture.resize_to_fill(width, height, FilterType::Triangle)
    } else {
        picture
    };
    let rgba = picture.into_rgba8();
    Some(Handle::from_rgba(rgba.width(), rgba.height(), rgba.into_raw()))
}
