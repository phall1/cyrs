//! The Python extension module `cypher._cypher` (spec 0004 §6). It has one
//! class, a session of `cyrs-agent` that takes and returns JSON; what users
//! see is written in Python, in `python/cypher/__init__.py`.

use std::sync::{Mutex, PoisonError};

use pyo3::prelude::*;

/// A session that answers JSON requests.
#[pyclass(module = "cypher._cypher", frozen)]
#[derive(Debug, Default)]
pub struct Session(Mutex<cyrs_agent::Session>);

#[pymethods]
impl Session {
    #[new]
    fn new() -> Self {
        Self::default()
    }

    /// Answers a request. Other Python threads run meanwhile.
    fn respond(&self, py: Python<'_>, request: &str) -> String {
        py.detach(|| {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .respond(request)
        })
    }
}

#[pymodule]
#[allow(clippy::used_underscore_items)] // The name Python imports.
fn _cypher(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<Session>()?;
    module.add("PROTO_VERSION", cyrs_agent::PROTO_VERSION)
}
