// SPDX-License-Identifier: MIT

use std::hash::{Hash, Hasher};

use rune::Color;

use crate::icons::FileCategory;
use crate::look::Look;
use crate::tokens::Token;

/// File-type category icon colours. `None` derives a theme-aware default.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct Category {
    pub documents: Option<Color>,
    pub code: Option<Color>,
    pub spreadsheets: Option<Color>,
    pub archives: Option<Color>,
    pub images: Option<Color>,
    pub audio: Option<Color>,
    pub video: Option<Color>,
}

fn hue(category: FileCategory) -> f32 {
    match category {
        FileCategory::Documents => 250.0,
        FileCategory::Code => 310.0,
        FileCategory::Spreadsheets => 145.0,
        FileCategory::Archives => 75.0,
        FileCategory::Images => 340.0,
        FileCategory::Audio => 195.0,
        FileCategory::Video => 25.0,
    }
}

fn derived(look: &Look, category: FileCategory) -> Color {
    let lightness = if look.kit.dark { 0.75 } else { 0.5 };
    rune::oklch(lightness, 0.15, hue(category))
}

fn slot(look: &Look, category: FileCategory) -> Option<Color> {
    let c = &look.slots.category;
    match category {
        FileCategory::Documents => c.documents,
        FileCategory::Code => c.code,
        FileCategory::Spreadsheets => c.spreadsheets,
        FileCategory::Archives => c.archives,
        FileCategory::Images => c.images,
        FileCategory::Audio => c.audio,
        FileCategory::Video => c.video,
    }
}

/// The icon colour for `category`: `category.icon.<name>`, else the theme-derived hue.
pub fn color(look: &Look, category: FileCategory) -> Color {
    slot(look, category).unwrap_or_else(|| derived(look, category))
}

pub fn documents(look: &Look) -> Color {
    color(look, FileCategory::Documents)
}

pub fn code(look: &Look) -> Color {
    color(look, FileCategory::Code)
}

pub fn spreadsheets(look: &Look) -> Color {
    color(look, FileCategory::Spreadsheets)
}

pub fn archives(look: &Look) -> Color {
    color(look, FileCategory::Archives)
}

pub fn images(look: &Look) -> Color {
    color(look, FileCategory::Images)
}

pub fn audio(look: &Look) -> Color {
    color(look, FileCategory::Audio)
}

pub fn video(look: &Look) -> Color {
    color(look, FileCategory::Video)
}

/// Everything the category colours read from `look`, as a memo version.
pub fn version(look: &Look) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    look.category_icons.hash(&mut h);
    for category in FileCategory::ALL {
        color(look, category).hash(&mut h);
    }
    h.finish()
}

pub const TOKENS: &[Token] = &[
    Token::color("category.icon.documents", documents, |l, v| {
        l.slots.category.documents = Some(v);
    }),
    Token::color("category.icon.code", code, |l, v| {
        l.slots.category.code = Some(v);
    }),
    Token::color("category.icon.spreadsheets", spreadsheets, |l, v| {
        l.slots.category.spreadsheets = Some(v);
    }),
    Token::color("category.icon.archives", archives, |l, v| {
        l.slots.category.archives = Some(v);
    }),
    Token::color("category.icon.images", images, |l, v| {
        l.slots.category.images = Some(v);
    }),
    Token::color("category.icon.audio", audio, |l, v| {
        l.slots.category.audio = Some(v);
    }),
    Token::color("category.icon.video", video, |l, v| {
        l.slots.category.video = Some(v);
    }),
];
