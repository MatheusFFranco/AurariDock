//! Native Windows OCR (`Windows.Media.Ocr`) on captured screen regions.
//! Runs on a short-lived worker thread; 0% CPU when idle, zero extra crates.

use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Security::Cryptography::CryptographicBuffer;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

use super::News;
use super::capture::Shot;
use crate::events::{AppEvent, EventSender};
use crate::net;

/// Normalizes recognized OCR lines by trimming whitespace, dropping blanks, and joining with `\n`.
pub fn join_ocr_lines(lines: &[String]) -> String {
    lines
        .iter()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Runs native `Windows.Media.Ocr` on a BGRA `Shot`.
pub fn recognize_shot(shot: &Shot) -> Result<String, String> {
    let w = shot.at.width();
    let h = shot.at.height();
    if w < 4 || h < 4 {
        return Err("Área pequena demais para leitura de texto.".into());
    }
    let expected = (w as usize).saturating_mul(h as usize).saturating_mul(4);
    if shot.px.len() != expected {
        return Err("Dados de imagem inválidos para OCR.".into());
    }

    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }

    let buffer = CryptographicBuffer::CreateFromByteArray(&shot.px)
        .map_err(|e| format!("Falha ao preparar imagem para OCR: {e}"))?;
    let bmp = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
        &buffer,
        BitmapPixelFormat::Bgra8,
        w,
        h,
        BitmapAlphaMode::Premultiplied,
    )
    .map_err(|e| format!("Falha ao criar bitmap de OCR: {e}"))?;

    let engine = OcrEngine::TryCreateFromUserProfileLanguages()
        .or_else(|_| {
            let langs = OcrEngine::AvailableRecognizerLanguages()?;
            for lang in &langs {
                if let Ok(eng) = OcrEngine::TryCreateFromLanguage(&lang) {
                    return Ok(eng);
                }
            }
            Err(windows::core::Error::empty())
        })
        .map_err(|_| "Nenhum pacote de idioma OCR instalado no Windows.".to_string())?;

    let result = engine
        .RecognizeAsync(&bmp)
        .and_then(|op| op.join())
        .map_err(|e| format!("Falha ao reconhecer texto: {e}"))?;

    let ocr_lines = result
        .Lines()
        .map_err(|e| format!("Falha ao ler linhas do OCR: {e}"))?;
    let mut collected = Vec::new();
    for line in &ocr_lines {
        if let Ok(txt) = line.Text() {
            collected.push(txt.to_string_lossy());
        }
    }

    let joined = join_ocr_lines(&collected);
    if joined.is_empty() {
        return Err("Nenhum texto detectado na área selecionada.".into());
    }
    Ok(joined)
}

/// Runs OCR in the background and delivers `AppEvent::Tool(News::Ocr(...))`.
pub fn run_async(shot: Shot, tx: EventSender) {
    net::spawn("ocr", move || {
        tx.send(AppEvent::Tool(News::Ocr(recognize_shot(&shot))));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::RectI;

    #[test]
    fn join_ocr_lines_trims_and_skips_blanks() {
        let lines = vec![
            "  Olá mundo  ".to_string(),
            "   ".to_string(),
            "".to_string(),
            "Segunda linha\t".to_string(),
        ];
        assert_eq!(join_ocr_lines(&lines), "Olá mundo\nSegunda linha");
        assert_eq!(join_ocr_lines(&[]), "");
    }

    #[test]
    fn recognize_shot_rejects_tiny_or_invalid_buffers() {
        let tiny = Shot {
            at: RectI { left: 0, top: 0, right: 2, bottom: 2 },
            px: vec![0xFF; 16],
        };
        assert!(recognize_shot(&tiny).is_err());

        let bad_len = Shot {
            at: RectI { left: 0, top: 0, right: 8, bottom: 8 },
            px: vec![0xFF; 12],
        };
        assert!(recognize_shot(&bad_len).is_err());
    }
}
