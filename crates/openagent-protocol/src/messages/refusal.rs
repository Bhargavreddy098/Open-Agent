//! Provider-neutral refusal content block.

use super::blocks::{BlockValidationError, set_once, validate_no_promoted_extra};
use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;

/// A canonical model refusal content block.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RefusalBlock {
    /// Human-readable refusal text produced by the model.
    pub refusal: String,
    /// Unknown block fields preserved verbatim.
    #[serde(flatten, default)]
    pub extra: BTreeMap<String, Value>,
}

impl RefusalBlock {
    /// Creates a refusal block.
    pub fn new(refusal: impl Into<String>) -> Self {
        Self {
            refusal: refusal.into(),
            extra: BTreeMap::new(),
        }
    }

    /// Validates block-local invariants: non-empty refusal text and no
    /// conflicting promoted key in `extra`.
    pub fn validate(&self) -> Result<(), BlockValidationError> {
        if self.refusal.trim().is_empty() {
            return Err(BlockValidationError::EmptyRefusal);
        }
        validate_no_promoted_extra(&self.extra, &[("refusal", "refusal")])?;
        Ok(())
    }
}

impl<'de> Deserialize<'de> for RefusalBlock {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct RefusalBlockVisitor;
        impl<'de> Visitor<'de> for RefusalBlockVisitor {
            type Value = RefusalBlock;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a RefusalBlock JSON object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut refusal: Option<String> = None;
                let mut extra = BTreeMap::new();
                while let Some(key) = map.next_key::<String>()? {
                    if key == "refusal" {
                        set_once(&mut refusal, map.next_value()?, "refusal")?;
                    } else {
                        if extra.contains_key(&key) {
                            return Err(de::Error::custom(format!("duplicate field `{key}`")));
                        }
                        let value = map.next_value()?;
                        extra.insert(key, value);
                    }
                }
                let refusal = refusal.ok_or_else(|| de::Error::missing_field("refusal"))?;
                Ok(RefusalBlock { refusal, extra })
            }
        }
        deserializer.deserialize_map(RefusalBlockVisitor)
    }
}
