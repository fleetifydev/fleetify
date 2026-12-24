//! The order names are listed in.

use std::cmp::Ordering;

use icu_collator::options::CollatorOptions;
use icu_collator::{Collator, CollatorBorrowed};
use icu_locale_core::Locale;

/// Compares names as a reader of one language expects, which is what the
/// browser's `localeCompare` does: `ç` after `c`, capitals beside their small
/// letters.
pub struct Collation(CollatorBorrowed<'static>);

impl Collation {
    /// The order for `locale`, a language tag such as `tr-TR`. One that isn't
    /// known gets the order all languages start from.
    pub fn new(locale: &str) -> Self {
        let locale = locale.parse().unwrap_or(Locale::UNKNOWN);
        let collator = Collator::try_new(locale.into(), CollatorOptions::default())
            .or_else(|_| Collator::try_new(Locale::UNKNOWN.into(), CollatorOptions::default()));
        // The data is compiled in, the root order's among it.
        Self(collator.expect("the root collation is compiled in"))
    }

    pub fn compare(&self, a: &str, b: &str) -> Ordering {
        self.0.compare(a, b)
    }
}
