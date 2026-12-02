use std::{process::Stdio, time::Duration};

use anyhow::{Context, Result, ensure};
use tokio::{io::AsyncWriteExt, process::Command, task::JoinHandle};

#[derive(Clone, Copy)]
pub enum Cue {
    Start,
    Stop,
}

impl Cue {
    fn wav(self) -> &'static [u8] {
        match self {
            Self::Start => include_bytes!("../assets/cabin-call-start.wav"),
            Self::Stop => include_bytes!("../assets/cabin-call-stop.wav"),
        }
    }
}

#[derive(Default)]
pub struct Sounds {
    playback: Option<JoinHandle<()>>,
}

impl Sounds {
    pub fn play(&mut self, cue: Cue, volume: u8) {
        self.schedule(cue, None, volume);
    }

    pub fn preview(&mut self, volume: u8) {
        self.schedule(Cue::Start, Some(Cue::Stop), volume);
    }

    fn schedule(&mut self, first: Cue, second: Option<Cue>, volume: u8) {
        if let Some(playback) = self.playback.take() {
            playback.abort();
        }
        if volume == 0 {
            return;
        }
        self.playback = Some(tokio::spawn(async move {
            for (index, cue) in std::iter::once(first).chain(second).enumerate() {
                if index > 0 {
                    tokio::time::sleep(Duration::from_millis(140)).await;
                }
                if let Err(error) = play(cue, volume).await {
                    eprintln!("DelphiScribe chime unavailable ({error:#}).");
                    break;
                }
            }
        }));
    }
}

impl Drop for Sounds {
    fn drop(&mut self) {
        if let Some(playback) = self.playback.take() {
            playback.abort();
        }
    }
}

async fn play(cue: Cue, volume: u8) -> Result<()> {
    let pulse_volume = u32::from(volume.min(100)) * 65_536 / 100;
    let mut child = Command::new("paplay")
        .args([
            "--client-name=DelphiScribe",
            "--stream-name=Recording chime",
            "--latency-msec=25",
            "--process-time-msec=10",
        ])
        .arg(format!("--volume={pulse_volume}"))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .context("start paplay")?;
    let mut stdin = child.stdin.take().context("open chime input")?;
    stdin.write_all(cue.wav()).await.context("write chime")?;
    drop(stdin);
    let output = child.wait_with_output().await.context("wait for paplay")?;
    ensure!(
        output.status.success(),
        "paplay exited with {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(())
}
