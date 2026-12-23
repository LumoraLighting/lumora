//! Check a Patch against a FixtureRegistry. Port of `lumora/link.py`.

use crate::fixtures::FixtureRegistry;
use crate::patch::Patch;

/// Patched fixture IDs missing from `registry`, sorted by ID. Read-only.
pub fn unregistered_fixtures(patch: &Patch, registry: &FixtureRegistry) -> Vec<String> {
    let mut missing: Vec<String> = patch
        .entries()
        .into_iter()
        .filter(|e| registry.number(&e.fixture).is_none())
        .map(|e| e.fixture)
        .collect();
    missing.sort();
    missing.dedup();
    missing
}
