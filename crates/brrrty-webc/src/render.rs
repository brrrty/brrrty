use std::path::{Path, PathBuf};

use crate::{Components, WebcError};

/// A WebC renderer: the components it knows and the project it stays in.
#[derive(Debug, Clone)]
pub struct Webc {
    _components: Components,
    _root: PathBuf,
}

impl Webc {
    pub fn new(root: impl Into<PathBuf>, components: Components) -> Self {
        Webc {
            _components: components,
            _root: root.into(),
        }
    }

    pub fn render(&self, _source: &str, _page_path: Option<&Path>) -> Result<String, WebcError> {
        Err(WebcError::Invalid(
            "static WebC rendering is not implemented".to_string(),
        ))
    }
}
