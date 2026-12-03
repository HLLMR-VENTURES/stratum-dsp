//! The internal modules are public with the `unstable` feature. Their privacy without it is
//! checked by a `compile_fail` doctest in `src/lib.rs`.
#![cfg(feature = "unstable")]

#[test]
fn internals_are_public_with_unstable() {
    let _ = stratum_dsp::features::key::templates::TemplateSet::Temperley;
}
