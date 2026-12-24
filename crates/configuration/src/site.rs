//! `SiteTcaConfiguration`: the TCA of the site configuration module.

use typo3_core::Package;

use crate::{Array, Error, Value, list, load};

/// The merged tables. The files of a directory are used in the order of their names, where PHP
/// has the order of the file system. `locales` are the locales of the system.
pub fn site_tca(packages: &[Package], locales: &[String]) -> Result<Array, Error> {
    let mut tca = Array::new();
    for package in packages {
        for name in list(package, "Configuration/SiteConfiguration")? {
            if let Some(value) = load(package, &name)? {
                let table = name.rsplit('/').next().unwrap_or_default();
                tca.insert(table, resolve(value, locales, &name)?);
            }
        }
    }
    for package in packages {
        if let Some(name) = list(package, "Configuration/SiteConfiguration/Overrides")?.first() {
            return Err(Error::new(format!(
                "unsupported: EXT:{}/{name}",
                package.key
            )));
        }
    }
    Ok(tca)
}

/// Replaces `$get: {rust: systemLocales}`.
fn resolve(value: Value, locales: &[String], file: &str) -> Result<Value, Error> {
    let Value::Array(array) = value else {
        return Ok(value);
    };
    if let Some(get) = array.get("$get") {
        if get.get("rust").and_then(Value::as_str) != Some("systemLocales") {
            return Err(Error::new(format!("unsupported: {file}: {get:?}")));
        }
        let items = locales.iter().map(|locale| {
            let item = [("label", locale), ("value", locale)];
            Value::Array(
                item.into_iter()
                    .map(|(key, value)| (key.into(), Value::from(value.as_str())))
                    .collect(),
            )
        });
        return Ok(Value::Array(Array::list(items)));
    }
    let array = array
        .into_iter()
        .map(|(key, value)| Ok((key, resolve(value, locales, file)?)))
        .collect::<Result<Array, Error>>()?;
    Ok(Value::Array(array))
}
