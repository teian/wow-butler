//! Serde models mirroring the Flutter app's JSON contracts exactly.
//!
//! Field names, enum names and defaults match the Dart `toJson`/`fromJson` so
//! existing Flutter-written files round-trip without migration. Timestamps are
//! kept as raw ISO-8601 strings (see [`crate::datetime`]) because Flutter mixes
//! local-naive and UTC forms with variable fractional precision; storing the
//! raw string guarantees byte-exact round-trips.

pub mod addon;
pub mod addon_category;
pub mod addon_folder;
pub mod app_settings;
pub mod game_flavor;
pub mod wow_installation;

pub use addon::*;
pub use addon_category::*;
pub use addon_folder::*;
pub use app_settings::*;
pub use game_flavor::*;
pub use wow_installation::*;

/// Generates a string-serialized enum that matches Flutter's `enum.name` JSON
/// representation and its lenient `tryParse(...) ?? default` deserialization
/// (unknown names fall back to `default` instead of erroring).
macro_rules! flutter_enum {
    ($name:ident { $($variant:ident => $str:literal),+ $(,)? }, default = $default:ident) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum $name {
            $($variant),+
        }

        impl $name {
            /// The Flutter `enum.name` string used in JSON.
            pub fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => $str),+
                }
            }

            /// Lenient parse mirroring Flutter's `tryParse` (None on unknown).
            pub fn try_parse(s: &str) -> Option<Self> {
                match s {
                    $($str => Some(Self::$variant),)+
                    _ => None,
                }
            }

            /// All variants in declaration order (like Dart's `values`).
            pub const VALUES: &'static [Self] = &[$(Self::$variant),+];
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.name())
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::$default
            }
        }

        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(self.name())
            }
        }

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let s = String::deserialize(deserializer)?;
                Ok(Self::try_parse(&s).unwrap_or(Self::$default))
            }
        }
    };
}

pub(crate) use flutter_enum;
