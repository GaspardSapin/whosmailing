//! The interface languages (spec `docs/specs/12-languages.md` section 3): the source of truth for the language codes.
//!
//! The TypeScript type `UiLanguage` is generated from this enum (`make types`), the page's registry is keyed by it and
//! the native confirmation window of the shell matches it exhaustively. Adding a language starts with one line of the
//! [`ui_languages!`] invocation below (the checklist is in section 6 of the spec).

use serde::{Deserialize, Serialize};

/// Declares [`UiLanguage`] from `Variant => "code"` lines: the enum (serialized as its code), `ALL` and `code()`.
macro_rules! ui_languages {
    ($($variant:ident => $code:tt),+ $(,)?) => {
        /// An interface language, a closed list. Serialized as its code (`"fr"`, `"en"`); any other value is refused
        /// when a request is decoded.
        #[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
        #[cfg_attr(
            feature = "ts",
            derive(ts_rs::TS),
            ts(export, export_to = "bindings.ts")
        )]
        pub enum UiLanguage {
            $(
                #[doc = concat!("The language of code `", $code, "`.")]
                #[serde(rename = $code)]
                $variant,
            )+
        }

        impl UiLanguage {
            /// Every language, in the order of the declaration.
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            /// The code of the language, the value on the wire.
            #[must_use]
            pub const fn code(self) -> &'static str {
                match self {
                    $(Self::$variant => $code),+
                }
            }
        }
    };
}

ui_languages! { Fr => "fr", En => "en" }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_is_serialized_as_its_code_and_read_back() {
        for &language in UiLanguage::ALL {
            let json = serde_json::to_string(&language).unwrap();
            assert_eq!(json, format!("\"{}\"", language.code()));
            assert_eq!(serde_json::from_str::<UiLanguage>(&json).unwrap(), language);
        }
        let mut codes: Vec<&str> = UiLanguage::ALL.iter().map(|l| l.code()).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(
            codes.len(),
            UiLanguage::ALL.len(),
            "two languages share a code"
        );
        for code in codes {
            assert!(
                code.bytes().all(|b| b.is_ascii_lowercase() || b == b'-'),
                "{code}"
            );
        }
    }

    #[test]
    fn an_unknown_code_is_refused() {
        for bad in [
            "\"zz\"",
            "\"FR\"",
            "\"Fr\"",
            "\"\"",
            "\"fr-FR\"",
            "null",
            "0",
        ] {
            assert!(serde_json::from_str::<UiLanguage>(bad).is_err(), "{bad}");
        }
    }
}
