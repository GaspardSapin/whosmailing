//! `AppPassword`: a Google app password, validated before anything else happens (spec 09 D2, D11, I62).
//!
//! An app password is 16 lowercase letters `a` to `z`; Google shows it in four groups of four separated by spaces.
//! Only that shape is accepted, so a real Google password pasted by mistake is refused here, locally, before any
//! network, keyring or database access. The value lives only in a [`Secret`]; the error type is a closed enum of
//! static texts and never holds a character of the input.

use std::fmt;

use whosmailing_net::Secret;

/// Number of letters in an app password.
pub const APP_PASSWORD_LETTERS: usize = 16;
/// Longest typed text that is looked at, in bytes, before the ignored characters are removed (a pasted block of
/// text is refused before it is walked). 16 letters, the groups' spaces and a few invisible characters of three
/// bytes each fit many times over; the CLI reads at most this many bytes from stdin too.
pub const MAX_TYPED_BYTES: usize = 256;
/// The invisible characters a copy from a web page can bring, ignored like a space: zero-width space, non-joiner
/// and joiner, word joiner, byte-order mark, soft hyphen, the two direction marks, the embedding and override
/// controls U+202A to U+202E and the isolates U+2066 to U+2069. Nothing visible is ever in this list.
const INVISIBLE: [char; 17] = [
    '\u{200b}', '\u{200c}', '\u{200d}', '\u{2060}', '\u{feff}', '\u{ad}', '\u{200e}', '\u{200f}',
    '\u{202a}', '\u{202b}', '\u{202c}', '\u{202d}', '\u{202e}', '\u{2066}', '\u{2067}', '\u{2068}',
    '\u{2069}',
];

/// Whether a typed character is ignored: any Unicode white space (`char::is_whitespace`: space, tab, new line,
/// U+00A0, U+2003, U+3000...) or one of [`INVISIBLE`].
fn is_ignored(c: char) -> bool {
    c.is_whitespace() || INVISIBLE.contains(&c)
}

/// Why a text is not an app password. Static texts only: the input is never in the error.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum AppPasswordError {
    /// The text is longer than 256 bytes.
    #[error("the text is too long to be an app password")]
    TooLong,
    /// After removing the spaces there are not exactly 16 characters.
    #[error("an app password has exactly 16 letters")]
    WrongLength,
    /// A character is not a lowercase letter `a` to `z`.
    #[error("an app password holds only the lowercase letters a to z")]
    NotLowercaseLetters,
}

/// A validated app password: exactly 16 characters `a` to `z`, in a [`Secret`].
///
/// `Debug` is redacted; there is no `Display`, `Serialize`, `Eq`, `Hash` or `Clone`.
pub struct AppPassword(Secret);

impl fmt::Debug for AppPassword {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AppPassword(<redacted>)")
    }
}

impl AppPassword {
    /// Validates what the user typed or pasted.
    ///
    /// Input: any text. Every Unicode white space and the invisible characters of a web page copy (see
    /// `INVISIBLE`: U+200B to U+200F, U+2060, U+FEFF, U+00AD, U+202A to U+202E, U+2066 to U+2069) are ignored;
    /// what is left must be exactly 16 characters `a` to `z`, so nothing visible is ever skipped. A text over
    /// [`MAX_TYPED_BYTES`] (256) bytes is refused first, before it is scanned. Output: the password, with the 16 letters
    /// and nothing else. Errors: [`AppPasswordError`], which never carries the input. Never panics.
    pub fn parse(text: &str) -> Result<AppPassword, AppPasswordError> {
        if text.len() > MAX_TYPED_BYTES {
            return Err(AppPasswordError::TooLong);
        }
        // First pass: count and check, building nothing, so a refused input leaves no copy of itself in memory
        // that nothing would wipe (the caller's own buffer is the only one).
        let mut count = 0_usize;
        let mut bad_letter = false;
        for c in text.chars().filter(|c| !is_ignored(*c)) {
            count += 1;
            bad_letter |= !c.is_ascii_lowercase();
        }
        if bad_letter {
            return Err(AppPasswordError::NotLowercaseLetters);
        }
        if count != APP_PASSWORD_LETTERS {
            return Err(AppPasswordError::WrongLength);
        }
        // Second pass, only for a valid value: exactly the final capacity, so the buffer never moves, and it is
        // owned by a `Secret` (zeroized on drop) from here on.
        let mut letters = String::with_capacity(APP_PASSWORD_LETTERS);
        letters.extend(text.chars().filter(|c| !is_ignored(*c)));
        Ok(AppPassword(Secret::new(letters)))
    }

    /// Re-validates a value read back from the keyring (invariant I64): a value that is not 16 letters is refused
    /// and never sent.
    ///
    /// This is the only place besides the keyring store that reads the secret's text, so that the engine needs no
    /// `expose` site of its own. Errors: as [`AppPassword::parse`].
    pub fn from_secret(secret: &Secret) -> Result<AppPassword, AppPasswordError> {
        AppPassword::parse(secret.expose())
    }

    /// Gives the secret away, for the keyring or the IMAP line.
    pub fn into_secret(self) -> Secret {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// An obvious fake: never a real app password.
    const FAKE: &str = "abcdefghijklmnop";

    fn text_of(p: AppPassword) -> String {
        p.into_secret().expose().to_owned()
    }

    #[test]
    fn sixteen_lowercase_letters_are_accepted() {
        assert_eq!(text_of(AppPassword::parse(FAKE).expect("valid")), FAKE);
    }

    #[test]
    fn google_s_four_groups_and_every_separator_are_removed() {
        for typed in [
            "abcd efgh ijkl mnop",
            " abcdefghijklmnop ",
            "abcd\tefgh\tijkl\tmnop",
            "abcd\u{a0}efgh\u{a0}ijkl\u{a0}mnop",
            "a b c d e f g h i j k l m n o p",
            "abcdefghijklmnop\n",
            "abcd\u{2003}efgh\u{3000}ijkl\u{2009}mnop\r\n",
            "\u{feff}abcd\u{200b}efgh\u{200c}ijkl\u{200d}mnop\u{2060}",
            "\u{202a}abcd\u{ad}efgh\u{200e}ijkl\u{200f}mnop\u{202c}\u{2066}\u{2069}",
        ] {
            assert_eq!(
                text_of(AppPassword::parse(typed).expect("valid")),
                FAKE,
                "{typed:?}"
            );
        }
    }

    #[test]
    fn the_wrong_shape_is_refused_with_the_right_reason() {
        let cases: [(&str, AppPasswordError); 14] = [
            ("", AppPasswordError::WrongLength),
            ("   ", AppPasswordError::WrongLength),
            ("abcdefghijklmno", AppPasswordError::WrongLength),
            ("abcdefghijklmnopq", AppPasswordError::WrongLength),
            ("ABCDEFGHIJKLMNOP", AppPasswordError::NotLowercaseLetters),
            ("abcdefghijklmno1", AppPasswordError::NotLowercaseLetters),
            ("abcdefghijklmno!", AppPasswordError::NotLowercaseLetters),
            (
                "abcdefghijklmn\u{e9}p",
                AppPasswordError::NotLowercaseLetters,
            ),
            ("abcdefghijklmno\n", AppPasswordError::WrongLength),
            ("abcdefghijklmno\u{200b}", AppPasswordError::WrongLength),
            (
                "abcdefghijklmn\u{ff4f}p",
                AppPasswordError::NotLowercaseLetters,
            ),
            (
                "abcdefghijklmn\u{2010}p",
                AppPasswordError::NotLowercaseLetters,
            ),
            (
                "abcdefghijklmn\u{e000}p",
                AppPasswordError::NotLowercaseLetters,
            ),
            ("abcdefghijklmno\0", AppPasswordError::NotLowercaseLetters),
        ];
        for (typed, expected) in cases {
            assert_eq!(
                AppPassword::parse(typed).expect_err("refused"),
                expected,
                "{typed:?}"
            );
        }
    }

    #[test]
    fn a_long_text_is_refused_before_it_is_walked() {
        let long = "a".repeat(MAX_TYPED_BYTES + 1);
        assert_eq!(
            AppPassword::parse(&long).expect_err("refused"),
            AppPasswordError::TooLong
        );
        // The cap itself is still looked at (and is too many letters).
        assert_eq!(
            AppPassword::parse(&"a".repeat(MAX_TYPED_BYTES)).expect_err("refused"),
            AppPasswordError::WrongLength
        );
        // A password with many invisible characters between the letters fits under the cap.
        let padded: String = FAKE
            .chars()
            .flat_map(|c| [c, '\u{200b}', '\u{200b}', ' '])
            .collect();
        assert!(padded.len() < MAX_TYPED_BYTES);
        assert!(AppPassword::parse(&padded).is_ok());
    }

    #[test]
    fn debug_is_redacted_and_errors_hold_no_input() {
        let p = AppPassword::parse(FAKE).expect("valid");
        assert!(!format!("{p:?}").contains(FAKE));
        let secret = p.into_secret();
        assert!(!format!("{secret:?}").contains(FAKE));
        let e = AppPassword::parse("SENTINELpasswordtext1").expect_err("refused");
        assert!(!format!("{e} {e:?}").contains("SENTINEL"));
    }

    #[test]
    fn a_stored_value_is_re_validated() {
        assert!(AppPassword::from_secret(&Secret::new(FAKE)).is_ok());
        for foreign in [
            "1//refresh-token-looking-value",
            "ABCDEFGHIJKLMNOP",
            "short",
            "",
        ] {
            assert!(
                AppPassword::from_secret(&Secret::new(foreign)).is_err(),
                "{foreign:?}"
            );
        }
    }

    proptest! {
        #[test]
        fn never_panics_and_never_leaks_the_input(text in ".{0,200}") {
            match AppPassword::parse(&text) {
                Ok(p) => {
                    let s = p.into_secret();
                    prop_assert_eq!(s.expose().len(), APP_PASSWORD_LETTERS);
                    prop_assert!(s.expose().bytes().all(|b| b.is_ascii_lowercase()));
                }
                Err(e) => {
                    // The error is one of three fixed values with fixed texts: it cannot hold the input.
                    let fixed = [
                        AppPasswordError::TooLong,
                        AppPasswordError::WrongLength,
                        AppPasswordError::NotLowercaseLetters,
                    ];
                    prop_assert!(fixed.contains(&e));
                    let shown = format!("{e} {e:?}");
                    prop_assert!(shown.len() < 100, "{shown}");
                }
            }
        }

        #[test]
        fn any_sixteen_letters_with_any_separators_parse(
            letters in "[a-z]{16}",
            seps in proptest::collection::vec(prop_oneof![Just(" "), Just("\t"), Just("\u{a0}"), Just("")], 17),
        ) {
            let mut typed = String::new();
            for (i, c) in letters.chars().enumerate() {
                typed.push_str(seps[i]);
                typed.push(c);
            }
            typed.push_str(seps[16]);
            let p = AppPassword::parse(&typed).expect("valid");
            let secret = p.into_secret();
            prop_assert_eq!(secret.expose(), letters.as_str());
        }
    }
}
