//! Embedded SIL OFL 1.1 fonts loaded into DirectWrite memory (no Windows install required).
//!
//! Includes compact Latin+UI subsets of:
//! - `Inter` (Regular, SemiBold)
//! - `Space Grotesk` (Medium, Bold)
//! - `Space Mono` (Regular, Bold)
//!
//! Non-Latin scripts (Cyrillic, Hebrew, Devanagari, CJK) automatically fall back
//! to Windows system fonts via DirectWrite's built-in font fallback.

use windows::Win32::Graphics::DirectWrite::{
    IDWriteFactory, IDWriteFactory5, IDWriteFontCollection, IDWriteFontSetBuilder1, IDWriteInMemoryFontFileLoader,
};
use windows::core::{HSTRING, Interface};

static INTER_REGULAR: &[u8] = include_bytes!("../../res/fonts/Inter-Regular.ttf");
static INTER_SEMIBOLD: &[u8] = include_bytes!("../../res/fonts/Inter-SemiBold.ttf");
static SPACE_GROTESK_MEDIUM: &[u8] = include_bytes!("../../res/fonts/SpaceGrotesk-Medium.ttf");
static SPACE_GROTESK_BOLD: &[u8] = include_bytes!("../../res/fonts/SpaceGrotesk-Bold.ttf");
static SPACE_MONO_REGULAR: &[u8] = include_bytes!("../../res/fonts/SpaceMono-Regular.ttf");
static SPACE_MONO_BOLD: &[u8] = include_bytes!("../../res/fonts/SpaceMono-Bold.ttf");

const ALL_FONTS: [&[u8]; 6] = [
    INTER_REGULAR,
    INTER_SEMIBOLD,
    SPACE_GROTESK_MEDIUM,
    SPACE_GROTESK_BOLD,
    SPACE_MONO_REGULAR,
    SPACE_MONO_BOLD,
];

/// Holds the in-memory DirectWrite font collection and keeps its loader registered
/// for the lifetime of the `TextCache` that owns it.
pub struct EmbeddedFonts {
    dwrite: IDWriteFactory,
    loader: IDWriteInMemoryFontFileLoader,
    pub collection: IDWriteFontCollection,
}

impl Drop for EmbeddedFonts {
    fn drop(&mut self) {
        unsafe {
            let _ = self.dwrite.UnregisterFontFileLoader(&self.loader);
        }
    }
}

impl EmbeddedFonts {
    /// Builds an in-memory `IDWriteFontCollection` from the embedded TTF subsets.
    /// Returns `None` gracefully if DirectWrite 5 isn't available on the host OS.
    pub fn load(dwrite: &IDWriteFactory) -> Option<Self> {
        struct LoaderGuard<'a> {
            dwrite: &'a IDWriteFactory,
            loader: Option<IDWriteInMemoryFontFileLoader>,
        }
        impl Drop for LoaderGuard<'_> {
            fn drop(&mut self) {
                if let Some(loader) = self.loader.take() {
                    unsafe {
                        let _ = self.dwrite.UnregisterFontFileLoader(&loader);
                    }
                }
            }
        }
        let f5: IDWriteFactory5 = dwrite.cast().ok()?;
        unsafe {
            let loader = f5.CreateInMemoryFontFileLoader().ok()?;
            dwrite.RegisterFontFileLoader(&loader).ok()?;
            let mut guard = LoaderGuard { dwrite, loader: Some(loader) };
            let builder: IDWriteFontSetBuilder1 = f5.CreateFontSetBuilder().ok()?.cast().ok()?;
            let mut added = 0usize;
            for bytes in ALL_FONTS {
                if let Some(ldr) = &guard.loader
                    && let Ok(file) = ldr.CreateInMemoryFontFileReference(
                        dwrite,
                        bytes.as_ptr().cast(),
                        bytes.len() as u32,
                        None,
                    )
                    && builder.AddFontFile(&file).is_ok()
                {
                    added += 1;
                }
            }
            if added == 0 {
                return None;
            }
            let set = builder.CreateFontSet().ok()?;
            let collection: IDWriteFontCollection = f5.CreateFontCollectionFromFontSet(&set).ok()?.cast().ok()?;
            let loader = guard.loader.take()?;
            Some(Self { dwrite: dwrite.clone(), loader, collection })
        }
    }

    /// Checks whether the embedded collection contains `family_name` (case-insensitive).
    pub fn has_family(&self, family_name: &str) -> bool {
        let mut index = 0u32;
        let mut exists = windows::core::BOOL(0);
        unsafe {
            self.collection
                .FindFamilyName(&HSTRING::from(family_name), &mut index, &mut exists)
                .is_ok()
                && exists.as_bool()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::DirectWrite::{DWRITE_FACTORY_TYPE_SHARED, DWriteCreateFactory};

    #[test]
    fn embedded_fonts_load_all_three_families() {
        let dwrite: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).expect("dwrite factory") };
        let fonts = EmbeddedFonts::load(&dwrite).expect("embedded font collection");
        assert!(fonts.has_family("Inter"), "Inter missing from embedded font collection");
        assert!(fonts.has_family("Space Grotesk"), "Space Grotesk missing from embedded font collection");
        assert!(fonts.has_family("Space Mono"), "Space Mono missing from embedded font collection");
        assert!(!fonts.has_family("DefinitelyNotARealFont"));
    }
}
