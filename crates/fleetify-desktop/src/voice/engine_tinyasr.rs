//! On-device TinyASR (`vendor/tinyasr`), in Rust and on the processor alone.
//! Blocking: invoked from `spawn_blocking`. It writes down one language, the
//! one it is told, with punctuation and capitals.

use std::path::Path;

use tinyasr::{Files, Models, Transcription, Word};

use super::engine_local::{decode_wav_16k_mono, LocalOut};
use super::packs::PackFiles;

const RATE: usize = tinyasr::SAMPLE_RATE as usize;

/// Quiet put before what is written down. Without some, a recording that starts
/// in the middle of a word can come back empty
/// (<https://github.com/dkaraush/tinyasr/issues/107>).
const LEAD: usize = RATE / 2;

/// How many readings of a sound are followed at once. With more than one, a long
/// stretch of fast speech can come back without a word
/// (<https://github.com/dkaraush/tinyasr/issues/91>).
const BEAM: usize = 1;

/// The text is empty where nothing was heard.
pub fn run(files: &PackFiles, wav: &[u8], language: &str) -> Result<LocalOut, String> {
    let samples = decode_wav_16k_mono(wav)?;
    if samples.is_empty() {
        return Err("no audio samples".into());
    }
    let (asr, vad) = (unpacked(&files.pack)?, unpacked(&files.vad)?);
    let models = Files {
        asr: &asr,
        vad: &vad,
    };
    let mut models = Models::load(models).map_err(|e| format!("load model: {e}"))?;
    drop((asr, vad));
    models.set_threads(threads());

    let mut text = String::new();
    let mut rest = &samples[..];
    // It can stop at a pause and leave out what was said after it (issue 107,
    // too). Asked for that alone, it hears it.
    while !rest.is_empty() {
        let (words, upto) = transcribe(&models, rest, language)?;
        for word in &words {
            if !text.is_empty() && !word.join {
                text.push(' ');
            }
            text.push_str(&word.text);
        }
        if words.is_empty() || upto == 0 {
            break;
        }
        rest = &rest[upto.min(rest.len())..];
    }
    Ok(LocalOut {
        text: text.trim().to_string(),
        language: Some(language.to_string()),
        duration_seconds: samples.len() as f64 / RATE as f64,
    })
}

/// The words it hears in `samples`, and up to which of them it looked.
fn transcribe(
    models: &Models,
    samples: &[f32],
    language: &str,
) -> Result<(Vec<Word>, usize), String> {
    /// It looks at 40 ms at a time.
    const FRAME: usize = RATE / 25;
    let mut heard = Transcription::new(models, language, BEAM)?;
    heard.push(&[0.0; LEAD]);
    heard.push(samples);
    heard.finish();
    let words = heard.by_ref().flatten().collect();
    let frames = (f64::from(heard.position()) * 25.0).round() as usize;
    Ok((words, (frames * FRAME).saturating_sub(LEAD)))
}

fn unpacked(path: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut bytes = Vec::new();
    let file = std::fs::File::open(path).map_err(|e| format!("open model: {e}"))?;
    flate2::read::GzDecoder::new(file)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("unpack model: {e}"))?;
    Ok(bytes)
}

/// As many as whisper.cpp takes. More of them wait for the slowest core.
fn threads() -> usize {
    const MOST: usize = 4;
    std::thread::available_parallelism().map_or(1, |cores| cores.get().min(MOST))
}
