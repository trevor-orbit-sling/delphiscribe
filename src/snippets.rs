//! Spoken snippet cues. A phrase that is exactly a saved cue is replaced by the
//! saved expansion, byte for byte, without cleanup.

use std::collections::HashSet;

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

pub const MAX_SNIPPETS: usize = 64;
pub const MAX_CUE_LENGTH: usize = 60;
pub const MAX_EXPANSION_LENGTH: usize = 2000;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Snippet {
    pub cue: String,
    pub expansion: String,
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
}

fn enabled_by_default() -> bool {
    true
}

/// Punctuation that transcription adds around a spoken cue.
fn is_edge_punctuation(character: char) -> bool {
    matches!(
        character,
        '.' | ','
            | '!'
            | '?'
            | ';'
            | ':'
            | '…'
            | '"'
            | '“'
            | '”'
            | '。'
            | '，'
            | '！'
            | '？'
            | '、'
    )
}

/// Lower case, single spaces, and no punctuation or space at either end.
pub fn normalize(text: &str) -> String {
    text.trim_matches(|character: char| character.is_whitespace() || is_edge_punctuation(character))
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Returns the expansion when the whole phrase is an enabled cue.
pub fn expansion<'a>(snippets: &'a [Snippet], phrase: &str) -> Option<&'a str> {
    let phrase = normalize(phrase);
    if phrase.is_empty() {
        return None;
    }
    snippets
        .iter()
        .find(|snippet| snippet.enabled && normalize(&snippet.cue) == phrase)
        .map(|snippet| snippet.expansion.as_str())
}

/// True while the words heard so far could still become an enabled cue.
pub fn could_become_cue(snippets: &[Snippet], partial: &str) -> bool {
    let partial = normalize(partial);
    !partial.is_empty()
        && snippets
            .iter()
            .any(|snippet| snippet.enabled && normalize(&snippet.cue).starts_with(&partial))
}

/// Appends an expansion unchanged, adding one space after earlier text.
pub fn append_expansion(output: &mut String, expansion: &str) {
    if !output.is_empty()
        && !output.ends_with(char::is_whitespace)
        && !expansion.starts_with(char::is_whitespace)
    {
        output.push(' ');
    }
    output.push_str(expansion);
}

pub fn validate(snippets: &[Snippet]) -> Result<()> {
    ensure!(
        snippets.len() <= MAX_SNIPPETS,
        "Use at most {MAX_SNIPPETS} snippets."
    );
    let mut cues = HashSet::new();
    for snippet in snippets {
        let cue = normalize(&snippet.cue);
        ensure!(
            !cue.is_empty()
                && snippet.cue == snippet.cue.trim()
                && snippet.cue.chars().count() <= MAX_CUE_LENGTH
                && !snippet.cue.chars().any(char::is_control),
            "Enter a cue of 1–{MAX_CUE_LENGTH} characters on one line."
        );
        ensure!(
            cues.insert(cue),
            "“{}” is already a cue. Edit the existing snippet to make changes.",
            snippet.cue
        );
        ensure!(
            !snippet.expansion.trim().is_empty()
                && snippet.expansion.chars().count() <= MAX_EXPANSION_LENGTH,
            "Enter snippet text of 1–{MAX_EXPANSION_LENGTH} characters."
        );
        ensure!(
            snippet
                .expansion
                .chars()
                .all(|character| !character.is_control() || matches!(character, '\n' | '\t')),
            "Snippet text can contain line breaks and tabs but no other control characters."
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snippet(cue: &str, expansion: &str) -> Snippet {
        Snippet {
            cue: cue.into(),
            expansion: expansion.into(),
            enabled: true,
        }
    }

    fn saved() -> Vec<Snippet> {
        vec![
            snippet("sign off", "Kind regards,\nTrevor\n"),
            snippet("my address", "12 Example St\n\tSydney NSW 2000"),
            Snippet {
                enabled: false,
                ..snippet("old phone", "0400 000 000")
            },
        ]
    }

    #[test]
    fn whole_phrase_cues_expand_exactly() {
        let snippets = saved();
        for heard in [
            "sign off",
            "Sign off.",
            "  SIGN   OFF!  ",
            "Sign off,",
            "“Sign off.”",
            "Sign off…",
        ] {
            assert_eq!(
                expansion(&snippets, heard),
                Some("Kind regards,\nTrevor\n"),
                "{heard}"
            );
        }
        assert_eq!(
            expansion(&snippets, "My address."),
            Some("12 Example St\n\tSydney NSW 2000")
        );
    }

    #[test]
    fn near_misses_longer_phrases_and_disabled_cues_do_not_expand() {
        let snippets = saved();
        for heard in [
            "sign of",
            "sign",
            "sign-off",
            "Sign, off.",
            "Please sign off.",
            "Sign off now.",
            "sign off sign off",
            "old phone",
            "",
            "...",
        ] {
            assert_eq!(expansion(&snippets, heard), None, "{heard}");
        }
    }

    #[test]
    fn a_partial_cue_is_held_until_it_diverges() {
        let snippets = saved();
        assert!(could_become_cue(&snippets, "Sign"));
        assert!(could_become_cue(&snippets, "sign off."));
        assert!(!could_become_cue(&snippets, "Sign the form"));
        assert!(!could_become_cue(&snippets, "old"));
        assert!(!could_become_cue(&snippets, ""));
    }

    #[test]
    fn expansions_are_appended_without_trimming() {
        let mut output = String::new();
        append_expansion(&mut output, "Kind regards,\nTrevor\n");
        assert_eq!(output, "Kind regards,\nTrevor\n");
        let mut output = "Thanks again.".to_owned();
        append_expansion(&mut output, "Kind regards,\nTrevor");
        assert_eq!(output, "Thanks again. Kind regards,\nTrevor");
        let mut output = "Thanks again.".to_owned();
        append_expansion(&mut output, "\n\nKind regards");
        assert_eq!(output, "Thanks again.\n\nKind regards");
    }

    #[test]
    fn validation_limits_cues_and_expansions() {
        assert!(validate(&saved()).is_ok());
        let too_many = (0..=MAX_SNIPPETS)
            .map(|index| snippet(&format!("cue {index}"), "text"))
            .collect::<Vec<_>>();
        assert!(validate(&too_many).is_err());
        for bad in [
            vec![snippet("", "text")],
            vec![snippet(" padded", "text")],
            vec![snippet("...", "text")],
            vec![snippet("two\nlines", "text")],
            vec![snippet(&"x".repeat(MAX_CUE_LENGTH + 1), "text")],
            vec![snippet("cue", "")],
            vec![snippet("cue", " \n ")],
            vec![snippet("cue", &"x".repeat(MAX_EXPANSION_LENGTH + 1))],
            vec![snippet("cue", "bell\u{7}")],
            vec![snippet("Sign off", "a"), snippet("sign off.", "b")],
        ] {
            assert!(validate(&bad).is_err(), "{bad:?}");
        }
    }
}
