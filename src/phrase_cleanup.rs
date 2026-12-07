use regex::Regex;
use std::{borrow::Cow, sync::LazyLock};

// Match an explicit correction whose replacement is a complete number or time
// at the end of this phrase. A trailing sentence can carry a separate meaning.
static CORRECTION: LazyLock<Regex> = LazyLock::new(|| {
    let number = concat!(
        r"(?:\d+(?:[.:]\d+)?(?:\s*(?:a\.?m|p\.?m)\.?)?",
        r"|zero|one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve",
        r"|thirteen|fourteen|fifteen|sixteen|seventeen|eighteen|nineteen|twenty)"
    );
    Regex::new(&format!(
        r"(?i)(?:^|\s)(?P<original>{number})(?:\s+|\s*[,;.…–—]+\s*)(?:actually|(?:sorry,?\s+)?i mean|make that)[, ]+\s*(?P<replacement>{number})(?P<punct>[.!?]?)$"
    ))
    .expect("compile spoken number correction")
});

fn is_filler(token: &str) -> bool {
    let lower = token
        .trim_matches(|c: char| !c.is_alphanumeric())
        .to_ascii_lowercase();
    let repeated = |head: &str, tail: char| {
        lower
            .strip_prefix(head)
            .is_some_and(|rest| rest.chars().all(|c| c == tail))
    };
    repeated("um", 'm')
        || repeated("uh", 'h')
        || repeated("uhm", 'm')
        || repeated("erm", 'm')
        || repeated("hmm", 'm')
}

/// Drop hesitation sounds such as "um" and "uh". Words that can carry meaning,
/// such as "like", are left for the cleanup model.
pub fn remove_fillers(phrase: &str) -> Cow<'_, str> {
    if !phrase.split_whitespace().any(is_filler) {
        return Cow::Borrowed(phrase);
    }
    let mut kept: Vec<String> = Vec::new();
    let mut capitalize = false;
    for token in phrase.split_whitespace() {
        if !is_filler(token) {
            let mut word = token.to_owned();
            if capitalize && let Some(first) = word.chars().next() {
                word.replace_range(..first.len_utf8(), &first.to_uppercase().to_string());
            }
            capitalize = false;
            kept.push(word);
            continue;
        }
        let stop = token
            .chars()
            .last()
            .filter(|c| matches!(c, '.' | '!' | '?'));
        match kept.last_mut() {
            None => capitalize = token.starts_with(char::is_uppercase),
            Some(previous) => {
                if let Some(stop) = stop
                    && !previous.ends_with(['.', '!', '?'])
                {
                    previous.truncate(previous.trim_end_matches([',', ';']).len());
                    previous.push(stop);
                } else if token.ends_with(',') && previous.ends_with(',') {
                    // "do not, um, cancel" reads "do not cancel".
                    previous.pop();
                }
                capitalize = previous.ends_with(['.', '!', '?']);
            }
        }
    }
    let mut text = kept.join(" ");
    if text.ends_with([',', ';']) {
        text.pop();
    }
    Cow::Owned(text)
}

pub fn correct(phrase: &str) -> Cow<'_, str> {
    let Some(captures) = CORRECTION.captures(phrase) else {
        return Cow::Borrowed(phrase);
    };
    let original = captures.name("original").unwrap();
    let mut replacement = captures["replacement"].to_owned();
    if original.start() > 0 && original.as_str().starts_with(char::is_lowercase) {
        replacement.make_ascii_lowercase();
    }
    Cow::Owned(format!(
        "{}{replacement}{}",
        &phrase[..original.start()],
        &captures["punct"]
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corrects_explicit_numbers_and_times_inside_the_uninserted_phrase() {
        assert_eq!(correct("Meet at two, actually three."), "Meet at three.");
        assert_eq!(correct("Meet at 2:00. Actually, 3:15."), "Meet at 3:15.");
        assert_eq!(correct("Put in 12, make that 13."), "Put in 13.");
        assert_eq!(
            correct("Meet at 2:00 PM — sorry, I mean 3:15 PM."),
            "Meet at 3:15 PM."
        );
    }

    #[test]
    fn removes_hesitation_sounds_only() {
        assert_eq!(
            remove_fillers("Um, so I think, uh, we should go."),
            "So I think we should go."
        );
        assert_eq!(
            remove_fillers("Meet at two. Uh. Then lunch."),
            "Meet at two. Then lunch."
        );
        assert_eq!(remove_fillers("I'll go, um."), "I'll go.");
        assert_eq!(
            remove_fillers("Please do not, uhm, cancel it."),
            "Please do not cancel it."
        );
        assert_eq!(
            remove_fillers("Hmm, let me check. Umm, okay."),
            "Let me check. Okay."
        );
        for text in [
            "I like the umbrella.",
            "Uhura met Ummah, and er is kept.",
            "Hum the tune, Mum.",
        ] {
            assert_eq!(remove_fillers(text), text);
        }
    }

    #[test]
    fn preserves_prose_identifiers_and_non_numeric_corrections() {
        for text in [
            "Two people are coming. Actually, three are still deciding.",
            "Look up AB-12, actually 13.",
            "Send it to Alex, I mean Jordan.",
            "Don't meet at two.",
            "Meet at two, actually three people might already be there.",
        ] {
            assert_eq!(correct(text), text);
        }
    }
}
