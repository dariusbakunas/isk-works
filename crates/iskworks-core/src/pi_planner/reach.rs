//! Whether a product can be made at all from the planets in range.

use std::collections::BTreeSet;

use super::catalogue::{PiCatalogue, Recipe};
use super::rank::OutOfReach;

/// What the planets in range and the market offer.
pub(super) struct Reach<'a> {
    pub(super) catalogue: &'a PiCatalogue,
    /// The products asked for, which are never bought.
    pub(super) picked: BTreeSet<i64>,
    /// Why a raw resource can't be extracted, if so.
    pub(super) resource: &'a dyn Fn(i64) -> Option<OutOfReach>,
    /// Some planet has a factory for the recipe.
    pub(super) hosts: &'a dyn Fn(&Recipe) -> bool,
    /// An input that may be bought instead of made.
    pub(super) buyable: &'a dyn Fn(i64) -> bool,
}

impl Reach<'_> {
    /// Why `product` can't be made, if so. An input that can be bought never
    /// stands in the way.
    pub(super) fn blocked(&self, product: i64) -> Option<OutOfReach> {
        let recipe = self.catalogue.recipe(product)?;
        for (input, _) in &recipe.inputs {
            let reason = if self.catalogue.tier(*input) == Some(0) {
                (self.resource)(*input)
            } else if !self.picked.contains(input) && (self.buyable)(*input) {
                None
            } else {
                self.blocked(*input)
            };
            if reason.is_some() {
                return reason;
            }
        }
        // A P1 is refined where its resource is extracted.
        (recipe.tier >= 2 && !(self.hosts)(recipe)).then_some(OutOfReach::NoFactoryPlanet)
    }
}
