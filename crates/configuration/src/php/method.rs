//! The methods of TYPO3 that have an operation, with their parameters.

use crate::Value;

pub const MANAGEMENT: &str = "TYPO3\\CMS\\Core\\Utility\\ExtensionManagementUtility";
pub const EXTBASE: &str = "TYPO3\\CMS\\Extbase\\Utility\\ExtensionUtility";

/// The name, the types and the default. Parameters without type take a string or null.
pub type Parameter = (&'static str, &'static str, Option<Default>);

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Default {
    Null,
    True,
    Zero,
    Text(&'static str),
    Empty,
}

impl Default {
    pub fn is(self, value: &Value) -> bool {
        match (self, value) {
            (Default::Null, Value::Null)
            | (Default::True, Value::Bool(true))
            | (Default::Zero, Value::Int(0)) => true,
            (Default::Text(default), Value::String(value)) => default == value,
            (Default::Empty, Value::Array(value)) => value.is_empty(),
            _ => false,
        }
    }
}

/// What a method changes, the key of `$GLOBALS`, and its parameters.
pub fn find(class: &str, name: &str) -> Option<(&'static str, &'static [Parameter])> {
    use self::Default::{Empty, Null, Text, True, Zero};
    const S: &str = "string";
    const A: &str = "array";
    const N: &str = "string|null";
    const TCA: &str = "TCA";
    const CONF: &str = "TYPO3_CONF_VARS";
    const NO_TEXT: Option<Default> = Some(Text(""));
    let is_extbase = match class {
        MANAGEMENT => false,
        EXTBASE => true,
        _ => return None,
    };
    Some(match name {
        "registerPlugin" if is_extbase => (
            TCA,
            &[
                ("extensionName", N, None),
                ("pluginName", N, None),
                ("pluginTitle", N, None),
                ("pluginIcon", N, Some(Null)),
                ("group", N, Some(Text("plugins"))),
                ("pluginDescription", S, NO_TEXT),
                ("flexForm", S, NO_TEXT),
            ],
        ),
        "configurePlugin" if is_extbase => (
            CONF,
            &[
                ("extensionName", N, None),
                ("pluginName", N, None),
                ("controllerActions", A, None),
                ("nonCacheableControllerActions", A, Some(Empty)),
                ("pluginType", N, Some(Null)),
            ],
        ),
        _ if is_extbase => return None,
        "addTCAcolumns" => (TCA, &[("table", S, None), ("columnArray", A, None)]),
        "addToAllTCAtypes" => (
            TCA,
            &[
                ("table", S, None),
                ("newFieldsString", S, None),
                ("typeList", S, NO_TEXT),
                ("position", S, NO_TEXT),
            ],
        ),
        "addFieldsToPalette" => (
            TCA,
            &[
                ("table", S, None),
                ("palette", S, None),
                ("addFields", S, None),
                ("insertionPosition", S, NO_TEXT),
            ],
        ),
        "addTcaSelectItem" => (
            TCA,
            &[
                ("table", S, None),
                ("field", S, None),
                ("item", A, None),
                ("relativeToField", S, NO_TEXT),
                ("relativePosition", S, NO_TEXT),
            ],
        ),
        "addTcaSelectItemGroup" => (
            TCA,
            &[
                ("table", S, None),
                ("field", S, None),
                ("groupId", S, None),
                ("groupLabel", S, None),
                ("position", N, Some(Text("bottom"))),
            ],
        ),
        "addRecordType" => (
            TCA,
            &[
                ("item", A, None),
                ("showItemList", S, None),
                ("additionalTypeInformation", A, Some(Empty)),
                ("position", S, NO_TEXT),
                ("table", S, Some(Text("tt_content"))),
            ],
        ),
        "addUserSetting" => (
            TCA,
            &[
                ("fieldName", S, None),
                ("fieldConfiguration", A, None),
                ("insertionPosition", S, NO_TEXT),
            ],
        ),
        "addStaticFile" => (
            TCA,
            &[("extKey", S, None), ("path", S, None), ("title", S, None)],
        ),
        "addPlugin" => (TCA, &[("itemArray", A, None), ("flexForm", S, NO_TEXT)]),
        "registerPageTSConfigFile" => (
            TCA,
            &[
                ("extKey", S, None),
                ("filePath", S, None),
                ("title", S, None),
            ],
        ),
        "addTypoScript" => (
            CONF,
            &[
                ("key", S, None),
                ("type", S, None),
                ("content", S, None),
                ("afterStaticUid", "int|string", Some(Zero)),
                ("includeInSiteSets", "bool", Some(True)),
            ],
        ),
        "addTypoScriptSetup" | "addTypoScriptConstants" => (
            CONF,
            &[
                ("content", S, None),
                ("includeInSiteSets", "bool", Some(True)),
            ],
        ),
        "addService" => (
            CONF,
            &[
                ("extKey", S, None),
                ("serviceType", S, None),
                ("serviceKey", S, None),
                ("info", A, None),
            ],
        ),
        _ => return None,
    })
}
