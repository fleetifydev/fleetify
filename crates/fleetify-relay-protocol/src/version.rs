//! Protocol versions, and how two ends agree on one.
//!
//! A protocol version fixes everything above the frozen bootstrap: the Noise
//! suite of the channel and the version of the wire schema. Version 1 is
//! [`NOISE_SUITE_V1`] with schema 1. Numbers from
//! [`ProtocolVersion::HYBRID_RESERVED_START`] up are reserved for versions whose
//! channel uses a hybrid post-quantum Noise suite; 0 is never a version.

use std::fmt;

/// The Noise suite of protocol version 1.
pub const NOISE_SUITE_V1: &str = "Noise_IK_25519_ChaChaPoly_BLAKE2s";

/// The most versions one end may offer in the bootstrap.
pub const MAX_OFFERS: usize = 32;

/// A protocol version: a non-zero 16-bit number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ProtocolVersion(u16);

impl ProtocolVersion {
    /// Version 1: [`NOISE_SUITE_V1`] and schema 1.
    pub const V1: Self = Self(1);

    /// The first number reserved for versions whose channel uses a hybrid
    /// post-quantum Noise suite. No such version is defined yet.
    pub const HYBRID_RESERVED_START: u16 = 0x8000;

    /// The version numbered `number`, or `None` for 0.
    pub const fn new(number: u16) -> Option<Self> {
        if number == 0 {
            None
        } else {
            Some(Self(number))
        }
    }

    /// The version's number.
    pub const fn get(self) -> u16 {
        self.0
    }

    /// The Noise suite this version's channel runs, or `None` for a version
    /// this build doesn't speak.
    pub const fn noise_suite(self) -> Option<&'static str> {
        match self.0 {
            1 => Some(NOISE_SUITE_V1),
            _ => None,
        }
    }

    /// Whether this build speaks the version.
    pub const fn is_supported(self) -> bool {
        self.noise_suite().is_some()
    }
}

impl fmt::Display for ProtocolVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "v{}", self.0)
    }
}

/// The versions this build speaks, in ascending order.
pub const SUPPORTED: &[ProtocolVersion] = &[ProtocolVersion::V1];

/// Why a [`VersionPolicy`] can't be made.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PolicyError {
    #[error("the policy offers no version this build speaks")]
    NothingOffered,
    #[error("the policy offers more than {MAX_OFFERS} versions")]
    TooManyOffers,
    #[error("the minimum version {0} is above every version offered")]
    MinimumAboveOffers(ProtocolVersion),
}

/// What one end puts in the bootstrap: the versions it speaks and the lowest
/// it accepts.
///
/// A version below the minimum is never chosen, whatever the other end
/// offers: the minimum is what keeps the relay from downgrading a channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionPolicy {
    offers: Vec<ProtocolVersion>,
    minimum: ProtocolVersion,
}

impl VersionPolicy {
    /// A policy offering `offers` (sorted and deduplicated here) with
    /// `minimum` as the floor. Versions this build doesn't speak are dropped.
    pub fn new(
        offers: impl IntoIterator<Item = ProtocolVersion>,
        minimum: ProtocolVersion,
    ) -> Result<Self, PolicyError> {
        let mut offers: Vec<ProtocolVersion> =
            offers.into_iter().filter(|v| v.is_supported()).collect();
        offers.sort_unstable();
        offers.dedup();
        if offers.is_empty() {
            return Err(PolicyError::NothingOffered);
        }
        if offers.len() > MAX_OFFERS {
            return Err(PolicyError::TooManyOffers);
        }
        if offers.last().is_some_and(|&highest| highest < minimum) {
            return Err(PolicyError::MinimumAboveOffers(minimum));
        }
        Ok(Self { offers, minimum })
    }

    /// Every version this build speaks, with the lowest of them as the
    /// minimum.
    pub fn this_build() -> Self {
        Self {
            offers: SUPPORTED.to_vec(),
            minimum: SUPPORTED[0],
        }
    }

    /// The versions offered, ascending.
    pub fn offers(&self) -> &[ProtocolVersion] {
        &self.offers
    }

    /// The lowest version this end accepts.
    pub fn minimum(&self) -> ProtocolVersion {
        self.minimum
    }

    /// The offers as the bootstrap carries them.
    pub(crate) fn offer_numbers(&self) -> Vec<u16> {
        self.offers.iter().map(|v| v.get()).collect()
    }
}

/// The version two ends settle on: the highest number both offer that is at
/// or above both minimums, or `None` when there is none. Both offer lists are
/// ascending, as the bootstrap requires.
pub fn select(
    offers_a: &[u16],
    minimum_a: u16,
    offers_b: &[u16],
    minimum_b: u16,
) -> Option<ProtocolVersion> {
    let floor = minimum_a.max(minimum_b);
    offers_a
        .iter()
        .rev()
        .copied()
        .filter(|&v| v >= floor)
        .find(|v| offers_b.binary_search(v).is_ok())
        .and_then(ProtocolVersion::new)
}
