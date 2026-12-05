use serde::Serialize;
use serde::de::DeserializeOwned;

/// Enum variants are named in exactly one place — the `serde` rename — so
/// `Display` and `FromStr` go through `serde_json` instead of a second,
/// hand-maintained table that could drift from the wire format.
pub(crate) fn name<T: Serialize>(value: &T) -> String {
    match serde_json::to_string(value) {
        Ok(text) => text.trim_matches('"').to_owned(),
        Err(_) => String::new(),
    }
}

pub(crate) fn parse<T: DeserializeOwned>(text: &str) -> Result<T, String> {
    serde_json::from_str::<T>(&format!("\"{text}\"")).map_err(|e| e.to_string())
}

macro_rules! wire_enum {
    ($ty:ty) => {
        impl ::std::fmt::Display for $ty {
            fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                f.write_str(&$crate::wire::name(self))
            }
        }

        impl ::std::str::FromStr for $ty {
            type Err = String;

            fn from_str(text: &str) -> ::std::result::Result<Self, Self::Err> {
                $crate::wire::parse(text)
            }
        }
    };
}

pub(crate) use wire_enum;
