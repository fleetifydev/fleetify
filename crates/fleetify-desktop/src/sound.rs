//! The short ding when an agent finishes, made here so the app needs no sound
//! file.

use std::f32::consts::TAU;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, StreamConfig, I24, U24};

/// How long it sounds, in seconds.
const LENGTH: f32 = 0.34;
/// What the system may take until the sound is out of the speakers.
const TAIL: f32 = 0.2;

/// Plays it on the default output, on a thread of its own. Nothing sounds
/// where there is no output.
pub fn ding() {
    let play = || {
        if let Err(error) = play() {
            tracing::warn!(error, "couldn't play the sound");
        }
    };
    if let Err(error) = std::thread::Builder::new().name("ding".into()).spawn(play) {
        tracing::warn!(%error, "couldn't play the sound");
    }
}

fn play() -> Result<(), String> {
    let host = cpal::default_host();
    let device = host.default_output_device().ok_or("no audio output")?;
    let config = device.default_output_config().map_err(|e| e.to_string())?;
    let format = config.sample_format();
    let config: StreamConfig = config.into();
    let stream = match format {
        SampleFormat::F32 => open::<f32>(&device, config),
        SampleFormat::F64 => open::<f64>(&device, config),
        SampleFormat::I8 => open::<i8>(&device, config),
        SampleFormat::I16 => open::<i16>(&device, config),
        SampleFormat::I24 => open::<I24>(&device, config),
        SampleFormat::I32 => open::<i32>(&device, config),
        SampleFormat::U8 => open::<u8>(&device, config),
        SampleFormat::U16 => open::<u16>(&device, config),
        SampleFormat::U24 => open::<U24>(&device, config),
        SampleFormat::U32 => open::<u32>(&device, config),
        other => Err(format!("unsupported sample format: {other:?}")),
    }?;
    stream.play().map_err(|e| e.to_string())?;
    std::thread::sleep(Duration::from_secs_f32(LENGTH + TAIL));
    Ok(())
}

fn open<T>(device: &cpal::Device, config: StreamConfig) -> Result<cpal::Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = usize::from(config.channels).max(1);
    let step = 1.0 / config.sample_rate as f32;
    let (mut at, mut turn) = (0.0, 0.0);
    device
        .build_output_stream(
            config,
            move |out: &mut [T], _| {
                for frame in out.chunks_mut(channels) {
                    turn = (turn + pitch(at) * step) % 1.0;
                    frame.fill(T::from_sample((turn * TAU).sin() * loudness(at)));
                    at += step;
                }
            },
            |error| tracing::warn!(%error, "the sound stopped"),
            None,
        )
        .map_err(|e| e.to_string())
}

/// From an A down to an E.
fn pitch(at: f32) -> f32 {
    ramp(880.0, 660.0, at / 0.18)
}

fn loudness(at: f32) -> f32 {
    const SILENT: f32 = 0.0001;
    const LOUD: f32 = 0.18;
    const RISES: f32 = 0.02;
    if at >= LENGTH {
        0.0
    } else if at < RISES {
        ramp(SILENT, LOUD, at / RISES)
    } else {
        ramp(LOUD, SILENT, (at - RISES) / 0.3)
    }
}

/// From one value to another by the same factor in the same time.
fn ramp(from: f32, to: f32, way: f32) -> f32 {
    from * (to / from).powf(way.min(1.0))
}
