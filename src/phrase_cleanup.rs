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
