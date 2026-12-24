//! `SiteTcaConfiguration`: the TCA of the site configuration module.

use crate::operation::{Context, evaluate, run};
use crate::{Array, Error, Instance, list, load};

/// The merged tables. The files of a directory are used in the order of their names, where PHP
/// has the order of the file system. As for the TCA, `TcaMigration` is not ported.
pub fn site_tca(instance: Instance) -> Result<Array, Error> {
    let mut context = Context {
        instance,
        tca: Array::new(),
        localconf: None,
    };
    for directory in [
        "Configuration/SiteConfiguration",
        "Configuration/SiteConfiguration/Overrides",
    ] {
        for package in &instance.packages.active {
            for name in list(package, directory)? {
                let Some(value) = load(package, &name)? else {
                    continue;
                };
                let error = |error: Error| error.at(format!("EXT:{}/{name}.yaml", package.key));
                if directory.ends_with("/Overrides") {
                    run(&mut context, &value).map_err(error)?;
                } else {
                    let table = name.rsplit('/').next().unwrap_or_default();
                    let value = evaluate(&context, &value).map_err(error)?;
                    context.tca.insert(table, value);
                }
            }
        }
    }
    Ok(context.tca)
}
