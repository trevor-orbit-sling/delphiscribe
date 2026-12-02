#[path = "../../../src/live.rs"]
mod live;
#[path = "../../../src/vocabulary.rs"]
mod vocabulary;

mod settings {
    #[derive(serde::Deserialize)]
    pub struct CustomWord {
        pub word: String,
        pub heard_as: Option<String>,
    }
}

use std::{
    fs::File,
    io::{self, BufRead, BufWriter, Write},
    path::PathBuf,
};

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use clap::Parser;
use serde::{Deserialize, Serialize};
use transcribe_cpp::{Model, Session, Stream};
use vocabulary::Vocabulary;

const MAX_MESSAGE_BYTES: usize = 65_536;
const MAX_PCM_BYTES: usize = 32_000;

#[derive(Parser)]
#[command(version, about = "DelphiScribe local streaming engine")]
struct Cli {
    /// A streaming Parakeet Unified English GGUF file.
    #[arg(long, required_unless_present = "probe_runtime")]
    model: Option<PathBuf>,
    /// Directory containing the native inference libraries.
    #[arg(long)]
    runtime: PathBuf,
    /// Optional DelphiScribe settings JSON with learned spellings.
    #[arg(long)]
    vocabulary: Option<PathBuf>,
    /// Load the native backend and report its availability without a model.
    #[arg(long)]
    probe_runtime: bool,
}

#[derive(Deserialize)]
struct Lexicon {
    #[serde(default)]
    custom_words: Vec<settings::CustomWord>,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Request {
    Start { id: u32 },
    Audio { id: u32, pcm: String },
    Finish { id: u32 },
    Cancel { id: u32 },
}

#[derive(Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
enum Event<'a> {
    Ready,
    Started {
        id: u32,
    },
    Text {
        id: u32,
        delta: &'a str,
        full: &'a str,
    },
    Finished {
        id: u32,
        text: &'a str,
        needs_recovery: bool,
    },
    Cancelled {
        id: u32,
    },
    Error {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<u32>,
        message: &'a str,
    },
}

fn send(output: &mut impl Write, event: Event<'_>) -> Result<()> {
    serde_json::to_writer(&mut *output, &event)?;
    output.write_all(b"\n")?;
    output.flush()?;
    Ok(())
}

fn packet(input: &mut impl BufRead, buffer: &mut Vec<u8>) -> Result<Option<Request>> {
    buffer.clear();
    loop {
        let block = input.fill_buf()?;
        if block.is_empty() {
            return if buffer.is_empty() {
                Ok(None)
            } else {
                bail!("unterminated protocol message")
            };
        }
        let boundary = block.iter().position(|byte| *byte == b'\n');
        let count = boundary.map_or(block.len(), |index| index + 1);
        ensure!(
            buffer.len() + count <= MAX_MESSAGE_BYTES,
            "protocol message is too large"
        );
        buffer.extend_from_slice(&block[..count]);
        input.consume(count);
        if boundary.is_some() {
            return serde_json::from_slice(buffer)
                .map(Some)
                .context("invalid protocol message");
        }
    }
}

fn decode_pcm(encoded: &str) -> Result<Vec<f32>> {
    let pcm = STANDARD.decode(encoded).context("invalid Base64 audio")?;
    ensure!(
        !pcm.is_empty() && pcm.len() <= MAX_PCM_BYTES && pcm.len().is_multiple_of(2),
        "expected up to one second of PCM16LE mono"
    );
    Ok(pcm
        .chunks_exact(2)
        .map(|bytes| f32::from(i16::from_le_bytes([bytes[0], bytes[1]])) / 32_768.0)
        .collect())
}

#[derive(Default)]
struct Published {
    raw: String,
    text: String,
}

impl Published {
    fn commit(
        &mut self,
        output: &mut impl Write,
        id: u32,
        snapshot: &str,
        final_update: bool,
        vocabulary: &Vocabulary,
    ) -> Result<bool> {
        let Some(update) = live::update(&self.raw, &self.text, snapshot, final_update, vocabulary)
        else {
            return Ok(false);
        };
        self.raw = update.raw;
        self.text = update.text;
        if let Some(delta) = update.suffix {
            if !delta.is_empty() {
                send(
                    output,
                    Event::Text {
                        id,
                        delta: &delta,
                        full: &self.text,
                    },
                )?;
            }
            Ok(false)
        } else {
            Ok(true)
        }
    }
}

fn record(
    mut stream: Stream<'_>,
    input: &mut impl BufRead,
    output: &mut impl Write,
    buffer: &mut Vec<u8>,
    id: u32,
    vocabulary: &Vocabulary,
) -> Result<()> {
    send(output, Event::Started { id })?;
    let mut published = Published::default();
    while let Some(request) = packet(input, buffer)? {
        match request {
            Request::Audio { id: active, pcm } if active == id => {
                let feed = decode_pcm(&pcm).and_then(|samples| Ok(stream.feed(&samples)?));
                match feed {
                    Ok(update) if update.committed_changed => {
                        published.commit(
                            output,
                            id,
                            &stream.text().committed,
                            false,
                            vocabulary,
                        )?;
                    }
                    Ok(_) => (),
                    Err(error) => {
                        send(
                            output,
                            Event::Finished {
                                id,
                                text: &published.text,
                                needs_recovery: true,
                            },
                        )?;
                        return send(
                            output,
                            Event::Error {
                                id: Some(id),
                                message: &error.to_string(),
                            },
                        );
                    }
                }
            }
            Request::Finish { id: active } if active == id => {
                let final_result = stream.finalize();
                let snapshot = stream.text();
                let final_text = if snapshot.full.is_empty() {
                    &snapshot.committed
                } else {
                    &snapshot.full
                };
                let needs_recovery = final_result.is_err()
                    || published.commit(output, id, final_text, true, vocabulary)?;
                send(
                    output,
                    Event::Finished {
                        id,
                        text: &published.text,
                        needs_recovery,
                    },
                )?;
                if let Err(error) = final_result {
                    send(
                        output,
                        Event::Error {
                            id: Some(id),
                            message: &error.to_string(),
                        },
                    )?;
                }
                return Ok(());
            }
            Request::Cancel { id: active } if active == id => {
                return send(output, Event::Cancelled { id });
            }
            Request::Start { id: other } if other != id => {
                send(
                    output,
                    Event::Error {
                        id: Some(other),
                        message: "Another recording is still active.",
                    },
                )?;
            }
            _ => (),
        }
    }
    Ok(())
}

fn serve(session: &mut Session, vocabulary: &Vocabulary) -> Result<()> {
    let mut input = io::stdin().lock();
    let mut output = BufWriter::new(io::stdout().lock());
    let mut buffer = Vec::new();
    send(&mut output, Event::Ready)?;
    while let Some(request) = packet(&mut input, &mut buffer)? {
        if let Request::Start { id } = request {
            match live::open(session) {
                Ok(stream) => record(stream, &mut input, &mut output, &mut buffer, id, vocabulary)?,
                Err(error) => send(
                    &mut output,
                    Event::Error {
                        id: Some(id),
                        message: &error.to_string(),
                    },
                )?,
            }
        }
    }
    Ok(())
}

fn run(cli: Cli) -> Result<()> {
    transcribe_cpp::disable_logging();
    transcribe_cpp::init_backends(&cli.runtime).context("load native inference backend")?;
    if cli.probe_runtime {
        send(&mut io::stdout().lock(), Event::Ready)?;
        return Ok(());
    }

    let model_path = cli.model.context("a local streaming model is required")?;
    let model = Model::load(&model_path)
        .with_context(|| format!("load streaming model {}", model_path.display()))?;
    ensure!(
        model.capabilities()?.supports_streaming,
        "The selected model does not support live transcription."
    );
    let mut session = model.session()?;
    {
        let mut stream = live::open(&mut session).context("start streaming model")?;
        stream.feed(&vec![0.0; live::WARM_SAMPLES])?;
        stream.finalize()?;
    }
    let vocabulary = match cli.vocabulary {
        Some(path) => {
            let contents: Lexicon =
                serde_json::from_reader(File::open(path)?).context("read vocabulary")?;
            Vocabulary::new(&contents.custom_words)?
        }
        None => Vocabulary::default(),
    };
    serve(&mut session, &vocabulary)
}

fn main() -> Result<()> {
    if let Err(error) = run(Cli::parse()) {
        send(
            &mut io::stdout().lock(),
            Event::Error {
                id: None,
                message: &format!("{error:#}"),
            },
        )?;
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn packet_returns_messages_until_eof() {
        let mut cursor =
            Cursor::new(b"{\"op\":\"start\",\"id\":51}\n{\"op\":\"finish\",\"id\":51}\n");
        let mut buffer = Vec::new();
        assert!(matches!(
            packet(&mut cursor, &mut buffer).unwrap(),
            Some(Request::Start { id: 51 })
        ));
        assert!(matches!(
            packet(&mut cursor, &mut buffer).unwrap(),
            Some(Request::Finish { id: 51 })
        ));
        assert!(packet(&mut cursor, &mut buffer).unwrap().is_none());
    }

    #[test]
    fn rejects_oversized_and_odd_length_pcm() {
        assert!(decode_pcm(&STANDARD.encode(vec![0; MAX_PCM_BYTES + 2])).is_err());
        assert!(decode_pcm("AA==").is_err());
        assert_eq!(decode_pcm("AIA=").unwrap(), [-1.0]);
    }

    #[test]
    fn final_delta_conflict_keeps_the_recovery_copy_only() {
        let mut output = Vec::new();
        let mut state = Published::default();
        assert!(
            !state
                .commit(
                    &mut output,
                    11,
                    "Earlier words",
                    false,
                    &Vocabulary::default()
                )
                .unwrap()
        );
        assert!(
            state
                .commit(&mut output, 11, "New words", true, &Vocabulary::default())
                .unwrap()
        );
        assert_eq!(state.text, "New words");
        assert_eq!(std::str::from_utf8(&output).unwrap().lines().count(), 1);
    }
}
