use anyhow::Result;
use regex::{Regex, RegexBuilder};

use crate::settings::CustomWord;

#[derive(Default)]
pub struct Vocabulary {
    rules: Option<Regex>,
    phrase_prefixes: Option<Regex>,
    spellings: Vec<String>,
}

impl Vocabulary {
    pub fn new(words: &[CustomWord]) -> Result<Self> {
        let mut spellings = words
            .iter()
            .flat_map(|entry| {
                std::iter::once((entry.word.as_str(), entry.word.as_str())).chain(
                    entry
                        .heard_as
                        .as_deref()
                        .map(|alias| (alias, entry.word.as_str())),
                )
            })
            .collect::<Vec<_>>();
        spellings.sort_by_key(|(matched, _)| std::cmp::Reverse(matched.chars().count()));
        let pattern = spellings
            .iter()
            .map(|(matched, _)| format!(r"({})", regex::escape(matched)))
            .collect::<Vec<_>>()
            .join("|");
        let rules = if pattern.is_empty() {
            None
        } else {
            Some(Regex::new(&format!(
                r"(?i)\b{{start-half}}(?:{pattern})\b{{end-half}}"
            ))?)
        };
        let prefixes = spellings
            .iter()
            .filter_map(|(matched, _)| phrase_prefix_pattern(matched))
            .collect::<Vec<_>>()
            .join("|");
        let phrase_prefixes = if prefixes.is_empty() {
            None
        } else {
            Some(
                RegexBuilder::new(&format!(r"(?i)\b{{start-half}}(?:{prefixes})\z"))
                    // Each optional character contributes multiple syntax levels.
                    // A valid 100-character phrase can exceed the default depth.
                    .nest_limit(512)
                    .build()?,
            )
        };
        Ok(Self {
            rules,
            phrase_prefixes,
            spellings: spellings
                .into_iter()
                .map(|(_, word)| word.to_owned())
                .collect(),
        })
    }

    /// Return the whole-word prefix whose learned spellings cannot change as text grows.
    pub fn stable_prefix<'a>(&self, committed: &'a str) -> &'a str {
        let mut cut = word_start(committed, committed.trim_end().len());
        if let Some(pending) = self
            .phrase_prefixes
            .as_ref()
            .and_then(|prefixes| prefixes.find(committed))
        {
            cut = cut.min(word_start(committed, pending.start()));
        }

        // An existing match can straddle this boundary even if the transcript
        // already contains words after it. Retreat a whole word so the prefix
        // also preserves the same regex word boundaries as the full text.
        if let Some(rules) = &self.rules {
            while let Some(overlap) = rules
                .find_iter(committed)
                .take_while(|matched| matched.start() < cut)
                .find(|matched| cut < matched.end())
            {
                cut = word_start(committed, overlap.start());
            }
        }

        committed[..cut].trim_end()
    }

    pub fn apply(&self, text: &str) -> String {
        let Some(rules) = &self.rules else {
            return text.to_owned();
        };
        rules
            .replace_all(text, |captures: &regex::Captures<'_>| {
                let index = (1..captures.len())
                    .find(|&index| captures.get(index).is_some())
                    .expect("replacement matched a vocabulary entry");
                &self.spellings[index - 1]
            })
            .into_owned()
    }
}

fn word_start(text: &str, at: usize) -> usize {
    text[..at]
        .char_indices()
        .rev()
        .find(|(_, character)| character.is_whitespace())
        .map_or(0, |(index, character)| index + character.len_utf8())
}

fn phrase_prefix_pattern(term: &str) -> Option<String> {
    let (first_word, rest) = term.split_at(term.find(char::is_whitespace)?);
    let mut pattern = regex::escape(first_word);
    let mut count = 0;
    // Nested optional groups accept a prefix while keeping the literal order.
    for character in rest.chars() {
        pattern.push_str("(?:");
        pattern.push_str(&regex::escape(character.encode_utf8(&mut [0; 4])));
        count += 1;
    }
    for _ in 0..count {
        pattern.push_str(")?");
    }
    Some(pattern)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_words_and_phrases_without_substrings_or_cascading() {
        let words = [
            CustomWord {
                word: "DelphiScribe".into(),
                heard_as: Some("delphi scribe".into()),
            },
            CustomWord {
                word: "C++".into(),
                heard_as: Some("see plus plus".into()),
            },
            CustomWord {
                word: "Delphi".into(),
                heard_as: None,
            },
            CustomWord {
                word: "Bêta".into(),
                heard_as: None,
            },
        ];
        let rules = Vocabulary::new(&words).unwrap();
        assert_eq!(
            rules.apply("DELPHI SCRIBE, DelphiScript, see plus plus, c++, BÊTA."),
            "DelphiScribe, DelphiScript, C++, C++, Bêta."
        );
    }

    #[test]
    fn holds_the_last_word_without_trimming_the_start() {
        let rules = Vocabulary::default();
        assert_eq!(rules.stable_prefix("  "), "");
        assert_eq!(rules.stable_prefix("Café"), "");
        assert_eq!(rules.stable_prefix("  Café\u{2003}stud"), "  Café");
        assert_eq!(rules.stable_prefix("Café study  "), "Café");
    }

    #[test]
    fn keeps_a_learned_phrase_together_only_while_it_can_match() {
        let rules = Vocabulary::new(&[CustomWord {
            word: "Bêta Delta".into(),
            heard_as: Some("blå båten at the coast".into()),
        }])
        .unwrap();

        for committed in ["Use BLÅ", "Use BLÅ B", "Use BLÅ BÅTEN AT TH"] {
            assert_eq!(rules.stable_prefix(committed), "Use");
        }
        assert_eq!(rules.stable_prefix("Use BLÅ BÅTEN around"), "Use BLÅ BÅTEN");
        assert_eq!(rules.stable_prefix("Use bêta del"), "Use");
        assert_eq!(
            rules.apply(rules.stable_prefix("Use BLÅ BÅTEN AT THE COAST next")),
            "Use Bêta Delta"
        );
    }

    #[test]
    fn holds_complete_matches_that_cross_the_last_whitespace_boundary() {
        let rules = Vocabulary::new(&[CustomWord {
            word: "NorthStar".into(),
            heard_as: Some("north star".into()),
        }])
        .unwrap();

        assert_eq!(rules.stable_prefix("The north star's"), "The");
        assert_eq!(
            rules.apply(rules.stable_prefix("The north star's position")),
            "The NorthStar's"
        );
    }

    #[test]
    fn accepts_a_phrase_at_the_settings_length_limit() {
        let alias = format!("a {}", "b".repeat(98));
        let rules = Vocabulary::new(&[CustomWord {
            word: "Alias".into(),
            heard_as: Some(alias.clone()),
        }])
        .unwrap();
        assert_eq!(rules.stable_prefix(&format!("Say {}", &alias[..98])), "Say");
        assert_eq!(
            rules.apply(rules.stable_prefix(&format!("Say {alias} next"))),
            "Say Alias"
        );
    }
}
