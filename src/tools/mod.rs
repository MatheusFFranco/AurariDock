//! The Tools tab: screenshots, and files into other formats.

pub mod capture;
pub mod choose;
pub mod color_picker;
pub mod convert;
pub mod documents;
pub mod libre;
pub mod locksmith;
pub mod media;
pub mod ocr;
pub mod office;
pub mod pages;
pub mod panel;
pub mod pdf;
pub mod picker;
pub mod pin;
pub mod ruler;
pub mod snap;

use capture::{Saved, Thumb};

/// What happens after selecting a region with the screenshot picker.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CaptureMode {
    #[default]
    Save,
    Ocr,
    Pin,
}

/// News from the background, the picker and drops.
#[derive(Debug)]
pub enum News {
    /// Files are being dragged over the island.
    DragIn,
    /// Files to convert.
    Files(Vec<String>),
    /// The last screenshots, the newest first.
    Shots(Vec<Thumb>),
    /// A screenshot was taken (or why it couldn't be).
    Shot(Result<Saved, String>),
    /// Recognized text from a screen region via `Windows.Media.Ocr`.
    Ocr(Result<String, String>),
    /// Processes holding locks on a file or folder (Windows Restart Manager).
    FileLocks { path: std::path::PathBuf, result: Result<Vec<locksmith::LockingProcess>, String> },
    /// How far job number `job` is (0..=1).
    Progress { job: u64, part: f32 },
    Converted { job: u64, outcome: convert::Outcome },
}
