use transcribe_cpp::{
    ParakeetBufferedStreamOptions, RunOptions, Session, Stream, StreamExtension, StreamOptions,
};

use crate::vocabulary::Vocabulary;

// Parakeet's trained (70, 2, 4) window at 80 ms per encoder frame.
// Re-encode less often on Intel Macs, where this model runs on the CPU.
const INTEL_MAC: bool = cfg!(all(target_os = "macos", target_arch = "x86_64"));
const CHUNK_MS: i32 = if INTEL_MAC { 560 } else { 160 };
const RIGHT_MS: i32 = if INTEL_MAC { 560 } else { 320 };
const LEFT_MS: i32 = 5600;
pub const WARM_SAMPLES: usize = ((CHUNK_MS + RIGHT_MS) * 16) as usize;

pub fn open(session: &mut Session) -> transcribe_cpp::Result<Stream<'_>> {
    session.stream(
        &RunOptions::default(),
        &StreamOptions {
            family: Some(StreamExtension::ParakeetBuffered(
                ParakeetBufferedStreamOptions {
                    left_ms: Some(LEFT_MS),
                    chunk_ms: Some(CHUNK_MS),
                    right_ms: Some(RIGHT_MS),
                },
            )),
            ..StreamOptions::default()
        },
    )
}

pub struct Update {
    pub raw: String,
    pub text: String,
    /// None when the final text and earlier published text disagree.
    pub suffix: Option<String>,
}

pub fn update(
    before_raw: &str,
    before_text: &str,
    snapshot: &str,
    final_update: bool,
    vocabulary: &Vocabulary,
) -> Option<Update> {
    let snapshot = snapshot.trim_start();
    let raw = if final_update {
        snapshot.trim_end()
    } else {
        vocabulary.stable_prefix(snapshot)
    };
    let grows = raw.starts_with(before_raw);
    if raw.is_empty() || raw == before_raw || (!final_update && !grows) {
        return None;
    }
    let text = vocabulary.apply(raw);
    let suffix = grows.then(|| text.strip_prefix(before_text)).flatten();
    if !final_update && suffix.is_none() {
        return None;
    }
    Some(Update {
        raw: raw.to_owned(),
        suffix: suffix.map(str::to_owned),
        text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::CustomWord;

    #[test]
    fn publishes_whole_words_once_and_flushes_the_final_word() {
        let vocabulary = Vocabulary::default();
        let first = update("", "", "Keep speak", false, &vocabulary).unwrap();
        assert_eq!(first.suffix.as_deref(), Some("Keep"));
        assert!(update(&first.raw, &first.text, "Keep speaking", false, &vocabulary).is_none());
        let second = update(
            &first.raw,
            &first.text,
            "Keep speaking until",
            false,
            &vocabulary,
        )
        .unwrap();
        assert_eq!(second.suffix.as_deref(), Some(" speaking"));
        let end = update(
            &second.raw,
            &second.text,
            "Keep speaking until.",
            true,
            &vocabulary,
        )
        .unwrap();
        assert_eq!(end.suffix.as_deref(), Some(" until."));
    }

    #[test]
    fn does_not_publish_speculative_vocab_or_rewrite_existing_text() {
        let vocabulary = Vocabulary::new(&[CustomWord {
            word: "DelphiScribe".into(),
            heard_as: Some("Delphi Scribe".into()),
        }])
        .unwrap();
        let prior = update("", "", "Try Delphi Scr", false, &vocabulary).unwrap();
        assert_eq!(prior.text, "Try");
        let next = update(
            &prior.raw,
            &prior.text,
            "Try Delphi Scribe now",
            false,
            &vocabulary,
        )
        .unwrap();
        assert_eq!(next.suffix.as_deref(), Some(" DelphiScribe"));
        let corrected = update(&next.raw, &next.text, "Open settings.", true, &vocabulary).unwrap();
        assert_eq!(corrected.text, "Open settings.");
        assert_eq!(corrected.suffix, None);
    }
}
