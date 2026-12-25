//! The path of a backend route: Symfony's `Route` with placeholders, defaults and requirements,
//! and what `UrlMatcher` and `UrlGenerator` do with it.

use indexmap::IndexMap;
use typo3_site::value::{Array, Value};

use crate::Error;
use crate::php::array_replace;
use crate::symfony::{InvalidParameter, Route, RouteOptions};

#[derive(Clone)]
pub struct PathPattern {
    route: Route,
}

impl PathPattern {
    /// Fails where Symfony throws on the first use of the route.
    pub fn new(
        path: &str,
        defaults: Array,
        requirements: &IndexMap<String, String>,
        utf8: bool,
    ) -> Result<Self, Error> {
        let options = RouteOptions {
            utf8,
            ..RouteOptions::default()
        };
        let route = Route::new(path, defaults, requirements, options, "", Vec::new())?;
        route.compile()?;
        Ok(Self { route })
    }

    /// `RouteCollection::addPrefix()`.
    pub fn prefixed(mut self, prefix: &str) -> Result<Self, Error> {
        let prefix = prefix.trim_matches('/');
        let path = format!("/{prefix}{}", self.path());
        self.route.set_path(&path)?;
        self.route.compile()?;
        Ok(self)
    }

    /// The path with `{name}` for each placeholder.
    pub fn path(&self) -> &str {
        self.route.path()
    }

    pub fn defaults(&self) -> &Array {
        self.route.defaults()
    }

    pub fn requirements(&self) -> &IndexMap<String, String> {
        self.route.requirements()
    }

    pub fn variables(&self) -> Result<Vec<String>, Error> {
        self.route.path_variables()
    }

    /// The defaults with the values of a decoded path, `None` if it does not match.
    pub fn match_path(&self, path: &[u8]) -> Result<Option<Array>, Error> {
        let Some(found) = self.route.match_path(path)? else {
            return Ok(None);
        };
        let mut arguments = self.defaults().clone();
        for (index, name) in found.names().iter().enumerate() {
            if let (Some(name), Some(value)) = (name, found.get(index)) {
                let name = String::from_utf8_lossy(name);
                arguments.insert(&*name, Value::from(&*String::from_utf8_lossy(value)));
            }
        }
        Ok(Some(arguments))
    }

    /// The encoded path of the route `name` with these values.
    pub fn generate(&self, name: &str, parameters: &Array) -> Result<String, Error> {
        let merged = array_replace(self.defaults(), parameters);
        let missing: Vec<_> = self
            .variables()?
            .into_iter()
            .filter(|variable| !merged.contains_key(variable.as_str()))
            .collect();
        if !missing.is_empty() {
            return Err(Error::new(
                "Symfony\\Component\\Routing\\Exception\\MissingMandatoryParametersException",
                0,
                format!(
                    "Some mandatory parameters are missing (\"{}\") to generate a URL for route \"{name}\".",
                    missing.join("\", \"")
                ),
            ));
        }
        let path = self.route.compile()?.path(self.defaults(), &merged);
        path.map_err(|error| {
            let message = match error {
                InvalidParameter::Requirement {
                    name: parameter,
                    expected,
                    given,
                } => format!(
                    "Parameter \"{parameter}\" for route \"{name}\" must match \"{expected}\" (\"{given}\" given) to generate a corresponding URL."
                ),
                InvalidParameter::DotSegment {
                    name: parameter,
                    given,
                } => format!(
                    "Parameter \"{parameter}\" for route \"{name}\" must not add \".\" or \"..\" segments to the path (\"{given}\" given) to generate a corresponding URL."
                ),
            };
            Error::new(
                "Symfony\\Component\\Routing\\Exception\\InvalidParameterException",
                0,
                message,
            )
        })
    }
}
