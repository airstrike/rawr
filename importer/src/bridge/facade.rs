//! A generation's facade plan, decoded and checked once for every step
//! that reads it: the runner table's rows, the rendering and the image the
//! runner embeds (#2653).

use std::cell::OnceCell;

use super::request;
use rawr_import_model::surface;

/// The facade plan of one generation's request, decoded and checked the
/// first time a step reads it and kept for the steps after it. It belongs
/// to one generation, whose request every read names.
#[derive(Default)]
pub struct Facade {
    plan: OnceCell<Option<surface::facade::Plan>>,
}

impl Facade {
    /// `request`'s facade plan, if it has one, decoded and checked on the
    /// first read. `request` is the generation's: each read gives the plan
    /// the first one decoded.
    ///
    /// # Errors
    ///
    /// A plan that doesn't decode is the importer's bug, which
    /// [`request::drift`] reports.
    pub fn plan<B: surface::Runner>(
        &self,
        request: &surface::Request<B>,
    ) -> Result<Option<&surface::facade::Plan>, request::Error> {
        if let Some(plan) = self.plan.get() {
            return Ok(plan.as_ref());
        }
        let decoded = request
            .facade_plan()
            .map(|bytes| {
                surface::facade::Plan::decode(bytes)
                    .map_err(|_| request::drift("generated profile bindings plan"))
            })
            .transpose()?;
        Ok(self.plan.get_or_init(|| decoded).as_ref())
    }
}
