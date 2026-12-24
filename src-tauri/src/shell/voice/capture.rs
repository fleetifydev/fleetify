//! Native microphone capture via cpal. Records PCM, downmixes to mono,
//! resamples to 16 kHz, and encodes a 16-bit WAV — the same format the
//! transcription engines expect — without touching the webview at all.
//!
//! This replaces the renderer-side getUserMedia + ScriptProcessorNode path
//! so no browser-style permission dialog appears on Windows (WASAPI handles
//! mic access as a trusted desktop app). macOS will show the system
//! permission dialog the first time (NSMicrophoneUsageDescription in Info.plist).

use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

pub struct VoiceDevice {
    pub id: String,
    pub name: String,
    /// The OS's current default input: what a recording with no pinned
    /// device opens.
    pub is_default: bool,
}

/// Live recording. The `cpal::Stream` is owned entirely by a dedicated audio
/// thread that builds, holds, and drops it — so the stream never crosses a
/// thread boundary and `RecordingState` is `Send` with NO `unsafe impl` on any
/// platform. This matters most on macOS, whose CoreAudio streams are
/// thread-affine (a blanket `unsafe impl Send` would be UB there); it's also
/// correct on Linux/ALSA and Windows/WASAPI. Only `Send` handles + the shared
/// sample buffer live here.
pub struct RecordingState {
    /// Dropping this sender signals the audio thread to drop the stream + exit.
    stop: mpsc::Sender<()>,
    /// The audio thread. Joined when the recording ends, so the stream is fully
    /// dropped (cpal callbacks stopped) before the captured samples are read or
    /// thrown away.
    audio: JoinHandle<()>,
    samples: Arc<Mutex<Vec<f32>>>,
    sample_rate: u32,
}

/// The string a device is listed and pinned under: the one cpal 0.15's
/// removed `Device::name()` returned, so a mic pinned before the upgrade stays
/// pinned. On ALSA that was the PCM name (`default`, `hw:CARD=…`), which cpal
/// now gives as the device id; the description name there is a human label
/// several PCMs share. On WASAPI (the endpoint's friendly name) and CoreAudio
/// (the device name) it is the description name.
///
/// ALSA's `null` PCM gets no key, as cpal 0.15 skipped it: it captures
/// silence. It is then neither listed nor matched by a pin, so a pin on it
/// falls back to the default like any device that is gone.
fn device_key(device: &cpal::Device) -> Option<String> {
    #[cfg(any(
        target_os = "linux",
        target_os = "dragonfly",
        target_os = "freebsd",
        target_os = "netbsd"
    ))]
    {
        device
            .id()
            .ok()
            .map(|id| id.id().to_string())
            .filter(|pcm| pcm != "null")
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "dragonfly",
        target_os = "freebsd",
        target_os = "netbsd"
    )))]
    {
        device.description().ok().map(|d| d.name().to_string())
    }
}

pub fn list_devices() -> Vec<VoiceDevice> {
    let host = cpal::default_host();
    let default_name = host.default_input_device().and_then(|d| device_key(&d));
    host.input_devices()
        .map(|devs| {
            devs.filter_map(|d| {
                device_key(&d).map(|n| VoiceDevice {
                    is_default: default_name.as_deref() == Some(n.as_str()),
                    id: n.clone(),
                    name: n,
                })
            })
            .collect()
        })
        .unwrap_or_default()
}

pub fn start(device_name: Option<&str>) -> Result<RecordingState, String> {
    let samples = Arc::new(Mutex::new(Vec::<f32>::new()));
    let (ready_tx, ready_rx) = mpsc::channel::<Result<u32, String>>();
    let (stop_tx, stop_rx) = mpsc::channel::<()>();
    let device_name = device_name.map(str::to_string);
    let samples_cb = samples.clone();

    // Build, hold, and drop the cpal stream entirely on this dedicated thread
    // so it never crosses a thread boundary (required for macOS CoreAudio;
    // harmless elsewhere). `start` blocks only until the stream reports ready.
    let audio = std::thread::Builder::new()
        .name("voice-capture".into())
        .spawn(
            move || match build_and_play(device_name.as_deref(), samples_cb) {
                Ok((stream, sample_rate)) => {
                    if ready_tx.send(Ok(sample_rate)).is_err() {
                        return; // caller gave up; drop the stream here.
                    }
                    // Keep the stream alive until stop is signalled (sender
                    // dropped or `()` sent), then drop it on THIS thread.
                    let _ = stop_rx.recv();
                    drop(stream);
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                }
            },
        )
        .map_err(|e| format!("spawn voice-capture thread: {e}"))?;

    match ready_rx.recv() {
        Ok(Ok(sample_rate)) => Ok(RecordingState {
            stop: stop_tx,
            audio,
            samples,
            sample_rate,
        }),
        Ok(Err(e)) => Err(e),
        Err(_) => Err("voice-capture thread exited before reporting status".into()),
    }
}

/// Open the input device, build the capture stream, and start it. Runs on the
/// dedicated audio thread; returns the live stream + its sample rate.
fn build_and_play(
    device_name: Option<&str>,
    samples: Arc<Mutex<Vec<f32>>>,
) -> Result<(cpal::Stream, u32), String> {
    let host = cpal::default_host();

    // A pinned device that is gone (unplugged, renamed, another machine's
    // name) falls back to the OS default rather than failing the recording.
    // cpal 0.15 listed only ALSA PCMs it could open; 0.18 lists them without
    // opening, so a pin can still match a PCM whose hardware is gone. One
    // that cannot report its input config is treated as gone too.
    let pinned = match device_name {
        Some(name) => {
            let found = host
                .input_devices()
                .map_err(|e| e.to_string())?
                .find(|d| device_key(d).as_deref() == Some(name));
            match found {
                None => {
                    tracing::warn!(target: "voice", device = name, "pinned input device not found, using the default");
                    None
                }
                Some(d) => match d.default_input_config() {
                    Ok(config) => Some((d, config)),
                    Err(e) => {
                        tracing::warn!(target: "voice", device = name, error = %e, "pinned input device cannot open, using the default");
                        None
                    }
                },
            }
        }
        None => None,
    };
    let (device, config) = match pinned {
        Some(pair) => pair,
        None => {
            let d = host
                .default_input_device()
                .ok_or_else(|| "No default input device".to_string())?;
            let config = d.default_input_config().map_err(|e| e.to_string())?;
            (d, config)
        }
    };

    let sample_rate = config.sample_rate();
    let channels = config.channels() as usize;
    let fmt = config.sample_format();
    let stream_config: cpal::StreamConfig = config.into();

    let stream = build_stream(&device, stream_config, fmt, channels, samples)?;
    stream.play().map_err(|e| e.to_string())?;

    tracing::info!(target: "voice", device = device_name.unwrap_or("default"), sample_rate, "recording started");
    Ok((stream, sample_rate))
}

/// Stop the stream and throw the captured samples away.
pub fn discard(state: RecordingState) {
    drop(state.stop);
    let _ = state.audio.join();
    tracing::info!(target: "voice", "recording discarded");
}

/// Stop the stream, encode captured samples to 16-bit mono 16 kHz WAV.
pub fn stop_and_encode(state: RecordingState) -> Vec<u8> {
    // Signal the audio thread to drop the stream (stops cpal callbacks), then
    // join so the drop completes before we read the captured samples.
    drop(state.stop);
    let _ = state.audio.join();
    let samples = state.samples.lock().unwrap().clone();
    tracing::info!(target: "voice", samples = samples.len(), "recording stopped");
    if samples.is_empty() {
        return vec![];
    }
    let samples_16k = resample(&samples, state.sample_rate, 16_000);
    encode_wav(&samples_16k, 16_000)
}

// ── stream builders ───────────────────────────────────────────────

fn build_stream(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    fmt: cpal::SampleFormat,
    channels: usize,
    samples: Arc<Mutex<Vec<f32>>>,
) -> Result<cpal::Stream, String> {
    // cpal 0.18 ranks every sample format when it picks a device's default
    // config (wider integers above I16, signed or not), so hardware that used
    // to open as I16 can now open as another PCM format. All of them convert
    // to f32 the same way; only the DSD formats are left out.
    use cpal::SampleFormat as F;
    match fmt {
        F::F32 => build_input::<f32>(device, config, channels, samples),
        F::F64 => build_input::<f64>(device, config, channels, samples),
        F::I8 => build_input::<i8>(device, config, channels, samples),
        F::I16 => build_input::<i16>(device, config, channels, samples),
        F::I24 => build_input::<cpal::I24>(device, config, channels, samples),
        F::I32 => build_input::<i32>(device, config, channels, samples),
        F::I64 => build_input::<i64>(device, config, channels, samples),
        F::U8 => build_input::<u8>(device, config, channels, samples),
        F::U16 => build_input::<u16>(device, config, channels, samples),
        F::U24 => build_input::<cpal::U24>(device, config, channels, samples),
        F::U32 => build_input::<u32>(device, config, channels, samples),
        F::U64 => build_input::<u64>(device, config, channels, samples),
        other => Err(format!("Unsupported sample format: {other:?}")),
    }
}

fn build_input<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    channels: usize,
    samples: Arc<Mutex<Vec<f32>>>,
) -> Result<cpal::Stream, String>
where
    T: cpal::SizedSample,
    f32: cpal::FromSample<T>,
{
    device
        .build_input_stream(
            config,
            move |data: &[T], _| push_mono(data, channels, &samples),
            |e| tracing::error!("cpal: {e}"),
            None,
        )
        .map_err(|e| e.to_string())
}

/// Downmix interleaved frames to mono f32. Integer samples scale to [-1, 1)
/// (i16 divides by 32768, as before); unsigned ones are centred first.
fn push_mono<T>(data: &[T], ch: usize, out: &Arc<Mutex<Vec<f32>>>)
where
    T: cpal::Sample,
    f32: cpal::FromSample<T>,
{
    let ch = ch.max(1);
    let mut locked = out.lock().unwrap();
    for chunk in data.chunks(ch) {
        let mono = chunk.iter().map(|&s| s.to_sample::<f32>()).sum::<f32>() / ch as f32;
        locked.push(mono);
    }
}

// ── DSP helpers ───────────────────────────────────────────────────

fn resample(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || input.is_empty() {
        return input.to_vec();
    }
    let ratio = from as f64 / to as f64;
    let len = ((input.len() as f64 / ratio).round() as usize).max(1);
    (0..len)
        .map(|i| {
            let idx = i as f64 * ratio;
            let i0 = idx.floor() as usize;
            let i1 = (i0 + 1).min(input.len() - 1);
            let frac = (idx - i0 as f64) as f32;
            input[i0] + (input[i1] - input[i0]) * frac
        })
        .collect()
}

/// 16-bit PCM mono WAV — same format whisper-rs and the cloud engines expect.
fn encode_wav(samples: &[f32], rate: u32) -> Vec<u8> {
    let data_len = samples.len() * 2;
    let mut buf = Vec::with_capacity(44 + data_len);
    macro_rules! u16le {
        ($v:expr) => {
            buf.extend_from_slice(&($v as u16).to_le_bytes())
        };
    }
    macro_rules! u32le {
        ($v:expr) => {
            buf.extend_from_slice(&($v as u32).to_le_bytes())
        };
    }
    buf.extend_from_slice(b"RIFF");
    u32le!(36 + data_len);
    buf.extend_from_slice(b"WAVE");
    buf.extend_from_slice(b"fmt ");
    u32le!(16);
    u16le!(1);
    u16le!(1);
    u32le!(rate);
    u32le!(rate * 2);
    u16le!(2);
    u16le!(16);
    buf.extend_from_slice(b"data");
    u32le!(data_len);
    for &s in samples {
        let s = s.clamp(-1.0, 1.0);
        let v: i16 = if s < 0.0 {
            (s * 32768.0) as i16
        } else {
            (s * 32767.0) as i16
        };
        buf.extend_from_slice(&v.to_le_bytes());
    }
    buf
}
