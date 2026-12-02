use std::{
    io::{self, Read},
    path::Path,
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
};

use anyhow::{Context, Result, ensure};
use tokio::sync::mpsc::UnboundedSender;

const RATE: usize = 16_000;
const LIMIT: usize = RATE * 120;
const BLOCK: usize = 320;
const LIVE_CHUNK: usize = BLOCK * 4;
const SILENCE_RMS: f32 = 0.0018;
const PHRASE_RMS: f32 = 0.004;
const PADDING: usize = RATE / 7;
const PAUSE: usize = RATE * 8 / 10;
const MIN_VOICE: usize = RATE * 16 / 100;
const PHRASE_LIMIT: usize = RATE * 30;

pub struct Recording {
    child: Child,
    reader: Option<JoinHandle<Capture>>,
    levels: Arc<Mutex<[f64; 6]>>,
}

pub struct Capture {
    pub samples: Vec<f32>,
    pub issue: Option<anyhow::Error>,
}

impl Recording {
    pub fn start(device: Option<&str>) -> Result<Self> {
        Self::start_with_segments(device, None)
    }

    pub fn start_with_segments(
        device: Option<&str>,
        segments: Option<UnboundedSender<Vec<f32>>>,
    ) -> Result<Self> {
        let buffer = match segments {
            Some(sender) => AudioBuffer::Phrases(Segmenter::new(sender)),
            None => AudioBuffer::Whole(Vec::with_capacity(RATE * 10)),
        };
        Self::start_capture(device, buffer)
    }

    pub fn start_live(device: Option<&str>, frames: UnboundedSender<Vec<f32>>) -> Result<Self> {
        Self::start_capture(
            device,
            AudioBuffer::Live(frames, Vec::with_capacity(LIVE_CHUNK)),
        )
    }

    fn start_capture(device: Option<&str>, buffer: AudioBuffer) -> Result<Self> {
        let mut command = Command::new("parec");
        command.args([
            "--raw",
            "--format=s16le",
            "--rate=16000",
            "--channels=1",
            "--latency-msec=20",
            "--process-time-msec=10",
            "--client-name=DelphiScribe",
        ]);
        if let Some(device) = device {
            command.arg("--device").arg(device);
        }
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .context("start parec; install PulseAudio utilities")?;
        let stdout = child.stdout.take().context("open microphone pipe")?;
        let levels = Arc::new(Mutex::new([0.0; 6]));
        let audio_levels = Arc::clone(&levels);
        let reader = thread::spawn(move || read_audio(stdout, buffer, &audio_levels));
        Ok(Self {
            child,
            reader: Some(reader),
            levels,
        })
    }

    pub fn levels(&self) -> Vec<f64> {
        self.levels.lock().unwrap().to_vec()
    }

    pub fn finish(mut self) -> Result<Capture> {
        let early_exit = match self.child.try_wait() {
            Ok(Some(status)) => Some(anyhow::anyhow!("microphone capture exited with {status}")),
            Ok(None) => None,
            Err(error) => Some(anyhow::Error::from(error).context("check microphone capture")),
        };
        self.stop();
        let mut capture = self
            .reader
            .take()
            .unwrap()
            .join()
            .map_err(|_| anyhow::anyhow!("microphone capture thread exited unexpectedly"))?;
        capture.issue = capture.issue.or(early_exit);
        Ok(capture)
    }

    fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        self.stop();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

enum AudioBuffer {
    Whole(Vec<f32>),
    Phrases(Segmenter),
    Live(UnboundedSender<Vec<f32>>, Vec<f32>),
}

impl AudioBuffer {
    fn push(&mut self, frame: &[f32], energy: f32) -> io::Result<()> {
        match self {
            Self::Whole(samples) => {
                let remaining = (LIMIT - samples.len()).min(frame.len());
                samples.extend_from_slice(&frame[..remaining]);
                Ok(())
            }
            Self::Phrases(segmenter) => segmenter.push(frame, energy),
            Self::Live(chunks, samples) => {
                samples.extend_from_slice(frame);
                if samples.len() < LIVE_CHUNK {
                    return Ok(());
                }
                send_audio(chunks, samples)
            }
        }
    }

    fn into_samples(self) -> Vec<f32> {
        match self {
            Self::Whole(samples) | Self::Live(_, samples) => samples,
            Self::Phrases(segmenter) => segmenter.samples,
        }
    }
}

fn read_audio(mut input: impl Read, mut buffer: AudioBuffer, levels: &Mutex<[f64; 6]>) -> Capture {
    let mut pcm = [0; BLOCK * 2];
    let mut block = [0.0; BLOCK];
    let issue = loop {
        let mut received = 0;
        let read_error = loop {
            if received == pcm.len() {
                break None;
            }
            match input.read(&mut pcm[received..]) {
                Ok(0) => break None,
                Ok(n) => received += n,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => break Some(error),
            }
        };
        let frame = &mut block[..received / 2];
        for (sample, bytes) in frame.iter_mut().zip(pcm[..received].chunks_exact(2)) {
            *sample = f32::from(i16::from_le_bytes([bytes[0], bytes[1]])) / 32_768.0;
        }
        if !frame.is_empty() {
            let energy = rms(frame);
            {
                let mut levels = levels.lock().unwrap();
                levels.rotate_left(1);
                levels[5] = f64::from((energy * 18.0).clamp(0.0, 1.0));
            }
            if let Err(error) = buffer.push(frame, energy) {
                break Some(error.into());
            }
        }
        if received < pcm.len() {
            break read_error
                .map(|error| anyhow::Error::from(error).context("read microphone PCM"));
        }
    };
    Capture {
        samples: buffer.into_samples(),
        issue,
    }
}

fn send_audio(sender: &UnboundedSender<Vec<f32>>, samples: &mut Vec<f32>) -> io::Result<()> {
    if let Err(error) = sender.send(std::mem::take(samples)) {
        *samples = error.0;
        return Err(io::Error::new(
            io::ErrorKind::BrokenPipe,
            "transcription worker exited",
        ));
    }
    Ok(())
}

struct Segmenter {
    completed: UnboundedSender<Vec<f32>>,
    lead: Vec<f32>,
    samples: Vec<f32>,
    voice: usize,
    quiet: usize,
}

impl Segmenter {
    fn new(completed: UnboundedSender<Vec<f32>>) -> Self {
        Self {
            completed,
            lead: Vec::with_capacity(PADDING + BLOCK),
            samples: Vec::new(),
            voice: 0,
            quiet: 0,
        }
    }

    fn push(&mut self, frame: &[f32], energy: f32) -> io::Result<()> {
        if energy >= SILENCE_RMS {
            self.samples.append(&mut self.lead);
            self.samples.extend_from_slice(frame);
            if self.quiet >= PAUSE {
                self.voice = 0;
            }
            self.quiet = 0;
            if energy >= PHRASE_RMS {
                self.voice += frame.len();
            }
        } else if self.samples.is_empty() {
            self.lead.extend_from_slice(frame);
            self.lead.drain(..self.lead.len().saturating_sub(PADDING));
        } else if self.quiet < PAUSE {
            self.samples.extend_from_slice(frame);
            self.quiet += frame.len();
            if self.quiet >= PAUSE && self.voice >= MIN_VOICE {
                // Each adjacent phrase gets its own padding from the quiet gap.
                let end = self.samples.len();
                self.lead.extend_from_slice(&self.samples[end - PADDING..]);
                self.samples.truncate(end - self.quiet + PADDING);
                return self.complete();
            }
        }
        // Keep listening during a monologue even if there is no natural pause.
        if self.samples.len() >= PHRASE_LIMIT {
            self.complete()?;
        }
        Ok(())
    }

    fn complete(&mut self) -> io::Result<()> {
        self.voice = 0;
        self.quiet = 0;
        send_audio(&self.completed, &mut self.samples)
    }
}

pub fn trim_silence(samples: &[f32]) -> &[f32] {
    let mut speech = samples
        .chunks(BLOCK)
        .enumerate()
        .filter(|(_, block)| rms(block) >= SILENCE_RMS);
    let Some((first, _)) = speech.next() else {
        return &[];
    };
    let last = speech.next_back().map_or(first, |(index, _)| index);
    &samples
        [(first * BLOCK).saturating_sub(PADDING)..samples.len().min((last + 1) * BLOCK + PADDING)]
}

fn rms(samples: &[f32]) -> f32 {
    (samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len().max(1) as f32).sqrt()
}

pub fn load_wav(path: &Path) -> Result<Vec<f32>> {
    let mut reader = hound::WavReader::open(path).context("open input WAV")?;
    let spec = reader.spec();
    ensure!(
        spec.channels == 1
            && spec.sample_rate as usize == RATE
            && spec.bits_per_sample == 16
            && spec.sample_format == hound::SampleFormat::Int,
        "WAV input must be mono 16 kHz PCM16"
    );
    ensure!(
        reader.duration() as usize <= LIMIT,
        "WAV exceeds the two-minute limit"
    );
    Ok(reader
        .samples::<i16>()
        .map(|sample| sample.map(|value| f32::from(value) / 32_768.0))
        .collect::<std::result::Result<_, _>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trims_edges_but_keeps_a_speech_lead_in() {
        let mut clip = vec![0.0; RATE * 3];
        clip[RATE..2 * RATE].fill(0.1);
        let kept = trim_silence(&clip);
        assert!(kept.len() > RATE && kept.len() < RATE * 2);
        assert_eq!(kept[0], 0.0);
        assert!(trim_silence(&[0.0; BLOCK]).is_empty());
    }

    #[test]
    fn hands_off_phrases_only_after_the_pause_and_retains_the_final_short_word() {
        let (sender, mut completed) = tokio::sync::mpsc::unbounded_channel();
        let mut capture = Segmenter::new(sender);
        feed(&mut capture, 0.0, RATE * 10);
        assert_eq!(capture.lead.len(), PADDING);

        feed(&mut capture, 0.1, MIN_VOICE);
        feed(&mut capture, 0.0, PAUSE - BLOCK);
        assert!(completed.try_recv().is_err());
        feed(&mut capture, 0.0, BLOCK);
        let first = completed.try_recv().unwrap();
        assert_eq!(first.len(), PADDING * 2 + MIN_VOICE);
        assert!(
            first[PADDING..PADDING + MIN_VOICE]
                .iter()
                .all(|&x| x == 0.1)
        );

        feed(&mut capture, 0.2, MIN_VOICE);
        feed(&mut capture, 0.0, PAUSE);
        let second = completed.try_recv().unwrap();
        assert_eq!(second.len(), first.len());
        assert!(
            second[PADDING..PADDING + MIN_VOICE]
                .iter()
                .all(|&x| x == 0.2)
        );

        feed(&mut capture, 0.3, MIN_VOICE - BLOCK);
        feed(&mut capture, 0.0, RATE * 10);
        assert!(completed.try_recv().is_err());
        assert_eq!(capture.samples.len(), PADDING + MIN_VOICE - BLOCK + PAUSE);
        assert_eq!(capture.samples[PADDING], 0.3);
    }

    #[test]
    fn capture_continues_after_a_phrase_reaches_the_length_limit() {
        let (sender, mut completed) = tokio::sync::mpsc::unbounded_channel();
        let mut capture = Segmenter::new(sender);
        feed(&mut capture, 0.1, PHRASE_LIMIT + BLOCK);
        assert_eq!(completed.try_recv().unwrap().len(), PHRASE_LIMIT);
        assert_eq!(capture.samples, vec![0.1; BLOCK]);
    }

    #[test]
    fn live_capture_sends_continuous_audio_and_returns_the_final_block_once() {
        let (sender, mut completed) = tokio::sync::mpsc::unbounded_channel();
        let samples = (0..LIVE_CHUNK * 2 + 37)
            .map(|sample| sample as i16)
            .collect::<Vec<_>>();
        let pcm = samples
            .iter()
            .flat_map(|sample| sample.to_le_bytes())
            .collect::<Vec<_>>();
        let capture = read_audio(
            &pcm[..],
            AudioBuffer::Live(sender, Vec::new()),
            &Mutex::new([0.0; 6]),
        );

        assert!(capture.issue.is_none());
        let first = completed.try_recv().unwrap();
        let second = completed.try_recv().unwrap();
        assert_eq!(first.len(), LIVE_CHUNK);
        assert_eq!(second.len(), LIVE_CHUNK);
        assert_eq!(capture.samples.len(), 37);
        assert!(completed.try_recv().is_err());
        assert_eq!(
            [first, second, capture.samples].concat(),
            samples
                .iter()
                .map(|&sample| f32::from(sample) / 32_768.0)
                .collect::<Vec<_>>(),
        );
    }

    #[test]
    fn live_capture_retains_samples_received_before_a_read_error() {
        struct Disconnected;

        impl Read for Disconnected {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "device disconnected",
                ))
            }
        }

        let (sender, _) = tokio::sync::mpsc::unbounded_channel();
        let input = (&[0_u8, 32, 0, 64][..]).chain(Disconnected);
        let capture = read_audio(
            input,
            AudioBuffer::Live(sender, Vec::new()),
            &Mutex::new([0.0; 6]),
        );
        assert_eq!(capture.samples, vec![0.25, 0.5]);
        assert!(format!("{:#}", capture.issue.unwrap()).contains("device disconnected"));
    }

    #[test]
    fn final_capture_retains_the_chunk_when_the_decoder_has_exited() {
        let (sender, completed) = tokio::sync::mpsc::unbounded_channel();
        drop(completed);
        let input = [0_u8; LIVE_CHUNK * 2];
        let capture = read_audio(
            &input[..],
            AudioBuffer::Live(sender, Vec::new()),
            &Mutex::new([0.0; 6]),
        );
        assert_eq!(capture.samples.len(), LIVE_CHUNK);
        assert!(capture.issue.is_some());
    }

    fn feed(capture: &mut Segmenter, level: f32, total: usize) {
        for _ in 0..total / BLOCK {
            capture.push(&[level; BLOCK], level).unwrap();
        }
    }
}
