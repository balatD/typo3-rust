//! `TYPO3\CMS\Core\Configuration\Tca\TcaEnrichment`.

use crate::array::{at, set_at, string_at};
use crate::operation::midnight;
use crate::{Array, Error, Instance, Value};

/// The columns that `ctrl` settings add, in the order upstream adds them.
const COLUMNS: &str = include_str!("enrichment.yaml");

/// 2106-01-01, the end of the range of an unsigned 32 bit timestamp.
const DAYS_TO_2106: i64 = 49_673;

/// `enrich()`.
pub fn enrich(instance: Instance, tca: &mut Array) -> Result<(), Error> {
    let columns = typo3_site::yaml::parse(COLUMNS, false).expect("valid YAML");
    let tables: Vec<String> = tca.keys().map(|key| key.to_php_string()).collect();
    for (setting, column) in columns.as_array().expect("a mapping").iter() {
        let setting = setting.to_php_string();
        let setting: Vec<&str> = setting.split('/').collect();
        for table in &tables {
            if setting == ["transOrigPointerField"]
                && at(tca, &[table, "ctrl", "languageField"]).is_some()
                && at(tca, &[table, "ctrl", "transOrigPointerField"]).is_none()
            {
                set_at(
                    tca,
                    &[table, "ctrl", "transOrigPointerField"],
                    "l10n_parent",
                )?;
            }
            let field = at(tca, &[&[table.as_str(), "ctrl"], &setting[..]].concat())
                .filter(|field| field.truthy());
            let Some(field) = field.map(Value::to_php_string) else {
                continue;
            };
            if matches!(at(tca, &[table, "columns", &field]), Some(Value::Array(_))) {
                continue;
            }
            let mut column = column.as_array().cloned().expect("a mapping");
            match setting[..] {
                ["enablecolumns", "endtime"] => {
                    let upper = Value::Int(midnight(instance, DAYS_TO_2106));
                    set_at(&mut column, &["config", "range", "upper"], upper)?;
                }
                ["transOrigPointerField"] => {
                    let language = string_at(tca, &[table, "ctrl", "languageField"]);
                    column.insert("displayCond", format!("FIELD:{language}:>:0").into());
                    set_at(&mut column, &["config", "foreign_table"], table.as_str())?;
                    let condition = format!(
                        "AND {{#{table}}}.{{#pid}}=###CURRENT_PID### AND {{#{table}}}.{{#{language}}} IN (-1,0)"
                    );
                    set_at(&mut column, &["config", "foreign_table_where"], condition)?;
                }
                _ => {}
            }
            set_at(tca, &[table, "columns", &field], column)?;
        }
    }
    Ok(())
}
