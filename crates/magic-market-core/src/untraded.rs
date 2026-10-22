//! Instrument codes a source reported without a last-traded price.

use std::fmt;

use crate::error::CoreError;

/// The requested instrument codes that a source reported without a
/// last-traded price, in request order and deduplicated.
///
/// The list travels on the provider error so the gRPC boundary can expose it
/// as a typed field instead of re-parsing the human-readable message. The
/// `Display` form is the wire reason string, so message and field stay
/// generated from one source.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UntradedInstruments(Vec<String>);

impl UntradedInstruments {
    /// Builds the list, rejecting an empty set or a code that would corrupt
    /// the comma-joined reason string.
    pub fn new(codes: impl IntoIterator<Item = String>) -> Result<Self, CoreError> {
        let mut unique: Vec<String> = Vec::new();
        for code in codes {
            let trimmed = code.trim();
            if trimmed.is_empty() || trimmed.contains(',') {
                return Err(CoreError::InvalidValue {
                    field: "untraded instrument",
                    value: code.clone(),
                    reason: "must be a non-empty code without a comma",
                });
            }
            if !unique.iter().any(|existing| existing == trimmed) {
                unique.push(trimmed.to_owned());
            }
        }
        if unique.is_empty() {
            return Err(CoreError::InvalidValue {
                field: "untraded instruments",
                value: String::new(),
                reason: "at least one code is required",
            });
        }
        Ok(Self(unique))
    }

    /// Instrument codes in request order.
    pub fn codes(&self) -> &[String] {
        &self.0
    }

    /// Number of distinct instruments.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether the list is empty; construction rejects this state, so callers
    /// only ever observe `false`.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Display for UntradedInstruments {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} instrument(s): {}",
            self.0.len(),
            self.0.join(",")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codes(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn keeps_request_order_and_drops_duplicates() {
        let list = UntradedInstruments::new(codes(&["600396", "603915", "600396"])).unwrap();
        assert_eq!(list.codes(), ["600396".to_owned(), "603915".to_owned()]);
        assert_eq!(list.to_string(), "2 instrument(s): 600396,603915");
    }

    #[test]
    fn rejects_empty_and_comma_carrying_codes() {
        assert!(UntradedInstruments::new(Vec::new()).is_err());
        assert!(UntradedInstruments::new(codes(&["600396,603915"])).is_err());
        assert!(UntradedInstruments::new(codes(&["  "])).is_err());
    }
}
