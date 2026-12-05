//! The microphone: the system's input device (or one named) read on its own thread, as
//! mono at [`crate::RATE`], kept for the game to take. A second of sound at most waits;
//! older goes first.

use crate::resample::{downmix, Resampler};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

/// The most samples kept untaken: one second.
const KEEP: usize = crate::RATE as usize;

pub struct Mic {
    buf: Arc<Mutex<VecDeque<f32>>>,
    level: Arc<AtomicU32>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    /// The device's name, as the system gives it.
    pub name: String,
}

/// The input devices' names, for the settings.
pub fn devices() -> Vec<String> {
    let host = cpal::default_host();
    host.input_devices().map(|d| d.filter_map(|d| d.description().ok().map(|n| n.name().to_string())).collect()).unwrap_or_default()
}

fn push(buf: &Mutex<VecDeque<f32>>, level: &AtomicU32, mono: Vec<f32>) {
    if mono.is_empty() {
        return;
    }
    let peak = mono.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    level.store(peak.to_bits(), Ordering::Relaxed);
    let mut b = buf.lock().unwrap_or_else(|e| e.into_inner());
    b.extend(mono);
    let over = b.len().saturating_sub(KEEP);
    b.drain(..over);
}

impl Mic {
    /// Open the input device named `want` (any part of its name), or the system's own.
    pub fn open(want: Option<&str>) -> Result<Mic, String> {
        let buf = Arc::new(Mutex::new(VecDeque::with_capacity(KEEP)));
        let level = Arc::new(AtomicU32::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel::<Result<String, String>>();
        let (b, l, s) = (buf.clone(), level.clone(), stop.clone());
        let want = want.map(str::to_lowercase);
        // The stream lives on this thread: on some systems it may not move between threads.
        let thread = std::thread::Builder::new()
            .name("voice mic".into())
            .spawn(move || {
                let host = cpal::default_host();
                let device = match &want {
                    Some(w) => host.input_devices().ok().and_then(|mut d| d.find(|d| d.description().is_ok_and(|n| n.name().to_lowercase().contains(w.as_str())))),
                    None => host.default_input_device(),
                };
                let Some(device) = device else {
                    let _ = tx.send(Err("no microphone".into()));
                    return;
                };
                let name = device.description().map(|n| n.name().to_string()).unwrap_or_else(|_| "microphone".into());
                let config = match device.default_input_config() {
                    Ok(c) => c,
                    Err(e) => {
                        let _ = tx.send(Err(format!("{name}: {e}")));
                        return;
                    }
                };
                let channels = usize::from(config.channels());
                let mut rs = Resampler::new(config.sample_rate(), crate::RATE);
                let err = |e| log::warn!("voice: microphone: {e}");
                let stream = match config.sample_format() {
                    cpal::SampleFormat::F32 => device.build_input_stream(&config.config(), move |d: &[f32], _: &_| push(&b, &l, rs.push(&downmix(d, channels))), err, None),
                    cpal::SampleFormat::I16 => device.build_input_stream(
                        &config.config(),
                        move |d: &[i16], _: &_| {
                            let f: Vec<f32> = d.iter().map(|s| f32::from(*s) / 32_768.0).collect();
                            push(&b, &l, rs.push(&downmix(&f, channels)))
                        },
                        err,
                        None,
                    ),
                    cpal::SampleFormat::U16 => device.build_input_stream(
                        &config.config(),
                        move |d: &[u16], _: &_| {
                            let f: Vec<f32> = d.iter().map(|s| (f32::from(*s) - 32_768.0) / 32_768.0).collect();
                            push(&b, &l, rs.push(&downmix(&f, channels)))
                        },
                        err,
                        None,
                    ),
                    cpal::SampleFormat::I32 => device.build_input_stream(
                        &config.config(),
                        move |d: &[i32], _: &_| {
                            let f: Vec<f32> = d.iter().map(|s| *s as f32 / 2_147_483_648.0).collect();
                            push(&b, &l, rs.push(&downmix(&f, channels)))
                        },
                        err,
                        None,
                    ),
                    other => {
                        let _ = tx.send(Err(format!("{name}: sample format {other:?} is not read")));
                        return;
                    }
                };
                let stream = match stream {
                    Ok(st) => st,
                    Err(e) => {
                        let _ = tx.send(Err(format!("{name}: {e}")));
                        return;
                    }
                };
                if let Err(e) = stream.play() {
                    let _ = tx.send(Err(format!("{name}: {e}")));
                    return;
                }
                let _ = tx.send(Ok(name));
                while !s.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(50));
                }
                drop(stream);
            })
            .map_err(|e| e.to_string())?;
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(name)) => Ok(Mic { buf, level, stop, thread: Some(thread), name }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => {
                stop.store(true, Ordering::Relaxed);
                Err("the microphone did not open in 5 s".into())
            }
        }
    }

    /// Every sample waiting, oldest first.
    pub fn take(&self) -> Vec<f32> {
        self.buf.lock().unwrap_or_else(|e| e.into_inner()).drain(..).collect()
    }

    /// The loudest sample of the newest block, 0 to 1 (a level meter).
    pub fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }
}

impl Drop for Mic {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
