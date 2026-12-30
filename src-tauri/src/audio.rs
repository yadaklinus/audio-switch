use serde::Serialize;
use std::collections::VecDeque;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use wasapi::{
    AudioClient, AudioRenderClient, DeviceEnumerator, Direction, Role, SampleType, StreamMode,
    WaveFormat,
};
use windows_core::init_mta;

const SAMPLE_RATE: usize = 48_000;
const CHANNELS: usize = 2;
const POLL_INTERVAL: Duration = Duration::from_millis(5);
const DEFAULT_CHECK_INTERVAL: Duration = Duration::from_millis(500);
const MAX_BUFFER_DURATION: usize = 300;
const TARGET_BUFFER_DURATION: usize = 50;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioDevice {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MirrorStatus {
    pub state: String,
    pub source_name: Option<String>,
    pub target_names: Vec<String>,
    pub error: Option<String>,
}

impl Default for MirrorStatus {
    fn default() -> Self {
        Self {
            state: "stopped".into(),
            source_name: None,
            target_names: Vec::new(),
            error: None,
        }
    }
}

#[derive(Default)]
pub struct AudioManager {
    stop_signal: Arc<AtomicBool>,
    status: Arc<Mutex<MirrorStatus>>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl AudioManager {
    pub fn status(&self) -> Result<MirrorStatus, String> {
        self.status
            .lock()
            .map(|status| status.clone())
            .map_err(|_| "Audio status is unavailable.".to_string())
    }

    pub fn start(&self, mut target_ids: Vec<String>) -> Result<(), String> {
        target_ids.sort_unstable();
        target_ids.dedup();
        if target_ids.is_empty() {
            return Err("Choose at least one additional audio output.".into());
        }

        let devices = list_devices()?;
        let default_device = devices
            .iter()
            .find(|device| device.is_default)
            .ok_or_else(|| "Windows does not have a default audio output.".to_string())?;
        let mut target_names = Vec::new();
        for id in &target_ids {
            let device = devices
                .iter()
                .find(|device| &device.id == id)
                .ok_or_else(|| {
                    "An audio output is no longer available. Refresh the list.".to_string()
                })?;
            if device.is_default {
                return Err("The Windows default output is already playing the audio.".into());
            }
            target_names.push(device.name.clone());
        }

        let mut worker = self
            .worker
            .lock()
            .map_err(|_| "The audio worker is unavailable.".to_string())?;
        if worker.as_ref().is_some_and(|handle| !handle.is_finished()) {
            return Err("Audio mirroring is already running.".into());
        }
        if let Some(finished) = worker.take() {
            finished
                .join()
                .map_err(|_| "The previous audio worker stopped unexpectedly.".to_string())?;
        }

        self.stop_signal.store(false, Ordering::SeqCst);
        {
            let mut status = self
                .status
                .lock()
                .map_err(|_| "Audio status is unavailable.".to_string())?;
            *status = MirrorStatus {
                state: "starting".into(),
                source_name: Some(default_device.name.clone()),
                target_names,
                error: None,
            };
        }

        let stop_signal = Arc::clone(&self.stop_signal);
        let status = Arc::clone(&self.status);
        *worker = Some(
            thread::Builder::new()
                .name("audio-switch-wasapi".into())
                .spawn(move || {
                    let result = run_mirroring(&target_ids, &stop_signal, &status);
                    if let Ok(mut current) = status.lock() {
                        match result {
                            Ok(()) => *current = MirrorStatus::default(),
                            Err(error) => {
                                current.state = "error".into();
                                current.error = Some(error);
                            }
                        }
                    }
                })
                .map_err(|error| format!("Could not start audio mirroring: {error}"))?,
        );
        Ok(())
    }

    pub fn stop(&self) -> Result<(), String> {
        self.stop_signal.store(true, Ordering::SeqCst);
        let mut worker = self
            .worker
            .lock()
            .map_err(|_| "The audio worker is unavailable.".to_string())?;
        if let Some(handle) = worker.take() {
            handle
                .join()
                .map_err(|_| "The audio worker stopped unexpectedly.".to_string())?;
        }
        *self
            .status
            .lock()
            .map_err(|_| "Audio status is unavailable.".to_string())? = MirrorStatus::default();
        Ok(())
    }
}

pub fn list_devices() -> Result<Vec<AudioDevice>, String> {
    thread::Builder::new()
        .name("audio-switch-enumerate".into())
        .spawn(enumerate_devices_on_com_thread)
        .map_err(|error| format!("Could not enumerate audio outputs: {error}"))?
        .join()
        .map_err(|_| "The audio device enumerator stopped unexpectedly.".to_string())?
}

fn enumerate_devices_on_com_thread() -> Result<Vec<AudioDevice>, String> {
    init_mta().map_err(|error| format!("Could not initialize Windows audio services: {error}"))?;

    let enumerator = DeviceEnumerator::new()
        .map_err(|error| format!("Could not enumerate audio outputs: {error}"))?;
    let default_id = enumerator
        .get_default_device_for_role(Direction::Render, Role::Multimedia)
        .and_then(|device| device.get_id())
        .map_err(|error| format!("Could not read the Windows default audio output: {error}"))?;
    let collection = enumerator
        .get_device_collection(Direction::Render)
        .map_err(|error| format!("Could not list audio outputs: {error}"))?;

    let mut devices = Vec::new();
    for result in &collection {
        let device = result.map_err(|error| format!("Could not read an audio output: {error}"))?;
        let id = device
            .get_id()
            .map_err(|error| format!("Could not read an audio output ID: {error}"))?;
        let name = device
            .get_friendlyname()
            .map_err(|error| format!("Could not read an audio output name: {error}"))?;
        devices.push(AudioDevice {
            is_default: id == default_id,
            id,
            name,
        });
    }
    devices.sort_by(|left, right| {
        right
            .is_default
            .cmp(&left.is_default)
            .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
    });
    Ok(devices)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SessionExit {
    Stopped,
    DefaultChanged,
}

fn run_mirroring(
    target_ids: &[String],
    stop_signal: &AtomicBool,
    status: &Mutex<MirrorStatus>,
) -> Result<(), String> {
    init_mta().map_err(|error| format!("Could not initialize Windows audio services: {error}"))?;

    while !stop_signal.load(Ordering::SeqCst) {
        match run_mirroring_session(target_ids, stop_signal, status)? {
            SessionExit::Stopped => return Ok(()),
            SessionExit::DefaultChanged => continue,
        }
    }
    Ok(())
}

fn run_mirroring_session(
    target_ids: &[String],
    stop_signal: &AtomicBool,
    status: &Mutex<MirrorStatus>,
) -> Result<SessionExit, String> {
    let enumerator = DeviceEnumerator::new()
        .map_err(|error| format!("Could not access Windows audio: {error}"))?;
    let source_device = enumerator
        .get_default_device_for_role(Direction::Render, Role::Multimedia)
        .map_err(|error| format!("Could not open the Windows default audio output: {error}"))?;
    let source_id = source_device
        .get_id()
        .map_err(|error| format!("Could not read the default output ID: {error}"))?;
    let source_name = source_device
        .get_friendlyname()
        .map_err(|error| format!("Could not read the default output name: {error}"))?;

    let mut targets = Vec::new();
    for id in target_ids {
        if id == &source_id {
            continue;
        }
        let device = enumerator
            .get_device(id)
            .map_err(|error| format!("Could not open a selected audio output: {error}"))?;
        let name = device
            .get_friendlyname()
            .map_err(|error| format!("Could not read a selected output name: {error}"))?;
        targets.push((device, name));
    }
    if targets.is_empty() {
        return Err("Choose an output other than the current Windows default.".into());
    }

    let format = WaveFormat::new(32, 32, SampleType::Float, SAMPLE_RATE, CHANNELS, None);
    let mut source_client = source_device
        .get_iaudioclient()
        .map_err(|error| format!("Could not open the default output stream: {error}"))?;
    let (source_buffer_duration, _) = source_client
        .get_device_period()
        .map_err(|error| format!("Could not read the default output format: {error}"))?;
    let source_mode = StreamMode::PollingShared {
        autoconvert: true,
        buffer_duration_hns: source_buffer_duration,
    };

    source_client
        .initialize_client(&format, Direction::Capture, source_mode, None)
        .map_err(|error| format!("Could not capture the default output: {error}"))?;
    let capture = source_client
        .get_audiocaptureclient()
        .map_err(|error| format!("Could not read the default output stream: {error}"))?;

    let mut outputs = Vec::with_capacity(targets.len());
    for (device, name) in targets {
        let mut client = device
            .get_iaudioclient()
            .map_err(|error| format!("Could not open {name}: {error}"))?;
        let (buffer_duration, _) = client
            .get_device_period()
            .map_err(|error| format!("Could not read the supported period for {name}: {error}"))?;
        client
            .initialize_client(
                &format,
                Direction::Render,
                StreamMode::PollingShared {
                    autoconvert: true,
                    buffer_duration_hns: buffer_duration,
                },
                None,
            )
            .map_err(|error| format!("Could not start audio on {name}: {error}"))?;
        let render = client
            .get_audiorenderclient()
            .map_err(|error| format!("Could not prepare audio on {name}: {error}"))?;
        client
            .start_stream()
            .map_err(|error| format!("Could not play audio on {name}: {error}"))?;
        outputs.push(OutputStream {
            name,
            client,
            render,
            queue: VecDeque::new(),
        });
    }

    source_client
        .start_stream()
        .map_err(|error| format!("Could not start capturing the default output: {error}"))?;
    if let Ok(mut current) = status.lock() {
        current.state = "running".into();
        current.source_name = Some(source_name);
        current.target_names = outputs.iter().map(|output| output.name.clone()).collect();
        current.error = None;
    }

    let bytes_per_frame = format.get_blockalign() as usize;
    let maximum_queued_bytes = bytes_per_frame * SAMPLE_RATE * MAX_BUFFER_DURATION / 1000;
    let target_buffer_frames = SAMPLE_RATE * TARGET_BUFFER_DURATION / 1000;
    let mut last_default_check = Instant::now();

    loop {
        if stop_signal.load(Ordering::SeqCst) {
            stop_streams(&source_client, &mut outputs);
            return Ok(SessionExit::Stopped);
        }

        if last_default_check.elapsed() >= DEFAULT_CHECK_INTERVAL {
            let current_default_id = enumerator
                .get_default_device_for_role(Direction::Render, Role::Multimedia)
                .and_then(|device| device.get_id())
                .map_err(|error| format!("Could not check the Windows default output: {error}"))?;
            if current_default_id != source_id {
                stop_streams(&source_client, &mut outputs);
                return Ok(SessionExit::DefaultChanged);
            }
            last_default_check = Instant::now();
        }

        while capture
            .get_next_packet_size()
            .map_err(|error| format!("The default output stream stopped: {error}"))?
            .unwrap_or(0)
            > 0
        {
            let mut packet = VecDeque::new();
            capture
                .read_from_device_to_deque(&mut packet)
                .map_err(|error| format!("Could not read the default output stream: {error}"))?;
            for output in &mut outputs {
                output.queue.extend(packet.iter().copied());
            }
        }

        let mut output_index = 0;
        while output_index < outputs.len() {
            let result = {
                let output = &mut outputs[output_index];
                let available_frames = output
                    .client
                    .get_available_space_in_frames()
                    .map_err(|error| error.to_string())
                    .map(|frames| frames as usize)
                    .and_then(|available_frames| {
                        if available_frames == 0 {
                            return Ok(());
                        }
                        trim_old_audio(&mut output.queue, maximum_queued_bytes, bytes_per_frame);
                        let queued_frames = output.queue.len() / bytes_per_frame;
                        let writable_frames = available_frames
                            .min(queued_frames.saturating_sub(target_buffer_frames));
                        if writable_frames == 0 {
                            return Ok(());
                        }
                        output
                            .render
                            .write_to_device_from_deque(writable_frames, &mut output.queue, None)
                            .map_err(|error| error.to_string())
                    });
                available_frames
            };
            if let Err(error) = result {
                let output = outputs.remove(output_index);
                if let Err(stop_error) = output.client.stop_stream() {
                    eprintln!(
                        "Could not stop audio playback on {}: {stop_error}",
                        output.name
                    );
                }
                let message = format!("Lost audio output {}: {error}", output.name);
                if let Ok(mut current) = status.lock() {
                    current.target_names = outputs
                        .iter()
                        .map(|remaining| remaining.name.clone())
                        .collect();
                    current.error = Some(message.clone());
                }
                if outputs.is_empty() {
                    stop_streams(&source_client, &mut outputs);
                    return Err(message);
                }
            } else {
                output_index += 1;
            }
        }
        thread::sleep(POLL_INTERVAL);
    }
}

struct OutputStream {
    name: String,
    client: AudioClient,
    render: AudioRenderClient,
    queue: VecDeque<u8>,
}

fn trim_old_audio(queue: &mut VecDeque<u8>, maximum_bytes: usize, bytes_per_frame: usize) {
    if queue.len() > maximum_bytes {
        let excess = queue.len() - maximum_bytes;
        let aligned_excess = excess.div_ceil(bytes_per_frame) * bytes_per_frame;
        for _ in 0..aligned_excess.min(queue.len()) {
            queue.pop_front();
        }
    }
}

fn stop_streams(source: &AudioClient, outputs: &mut [OutputStream]) {
    if let Err(error) = source.stop_stream() {
        eprintln!("Could not stop the audio capture stream: {error}");
    }
    for output in outputs {
        if let Err(error) = output.client.stop_stream() {
            eprintln!("Could not stop audio playback on {}: {error}", output.name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trims_stale_audio_only_at_frame_boundaries() {
        let mut audio = VecDeque::from((0..20).collect::<Vec<u8>>());

        trim_old_audio(&mut audio, 8, 4);

        assert_eq!(audio, VecDeque::from(vec![12, 13, 14, 15, 16, 17, 18, 19]));
    }

    #[test]
    fn keeps_audio_below_the_queue_limit() {
        let mut audio = VecDeque::from(vec![1, 2, 3, 4, 5, 6, 7, 8]);

        trim_old_audio(&mut audio, 8, 4);

        assert_eq!(audio, VecDeque::from(vec![1, 2, 3, 4, 5, 6, 7, 8]));
    }
}
