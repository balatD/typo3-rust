//! The ViewHelpers of `typo3fluid/fluid` (`TYPO3Fluid\Fluid\ViewHelpers`).

use std::rc::Rc;

use typo3_php::Value;

use crate::error::{Exception, Result};
use crate::php;
use crate::resolver::ViewHelperRegistry;
use crate::view_helper::ViewHelper;

mod collection;
mod control;
mod format;
pub(crate) mod structure;

pub use control::{register_condition_arguments, register_constant};
pub use structure::{SLOT_VIEW_HELPER, SlotClosure};

/// The PHP namespace of the standalone ViewHelpers.
pub const NAMESPACE: &str = "TYPO3Fluid\\Fluid\\ViewHelpers";

macro_rules! class {
    ($name:literal) => {
        fn class_name(&self) -> &str {
            concat!("TYPO3Fluid\\Fluid\\ViewHelpers\\", $name)
        }

        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    };
}
pub(crate) use class;

fn register<V: ViewHelper + Default + 'static>(registry: &ViewHelperRegistry, class: &str) {
    registry.register(class, || Rc::new(V::default()) as Rc<dyn ViewHelper>);
}

/// Registers every standalone ViewHelper, the structure placeholder and the component adapter.
pub fn register_standalone(registry: &ViewHelperRegistry) {
    macro_rules! all {
        ($($module:ident :: $type:ident => $name:literal,)*) => {
            $(register::<$module::$type>(registry, concat!("TYPO3Fluid\\Fluid\\ViewHelpers\\", $name));)*
        };
    }
    all! {
        control::Alias => "AliasViewHelper",
        control::CacheDisable => "Cache\\DisableViewHelper",
        control::CacheStatic => "Cache\\StaticViewHelper",
        control::Case => "CaseViewHelper",
        control::Comment => "CommentViewHelper",
        control::Constant => "ConstantViewHelper",
        control::Cycle => "CycleViewHelper",
        control::Debug => "DebugViewHelper",
        control::DefaultCase => "DefaultCaseViewHelper",
        control::Else => "ElseViewHelper",
        control::For => "ForViewHelper",
        control::GroupedFor => "GroupedForViewHelper",
        control::If => "IfViewHelper",
        control::Inline => "InlineViewHelper",
        control::Or => "OrViewHelper",
        control::Spaceless => "SpacelessViewHelper",
        control::Switch => "SwitchViewHelper",
        control::Then => "ThenViewHelper",
        control::Variable => "VariableViewHelper",
        structure::Argument => "ArgumentViewHelper",
        structure::Fragment => "FragmentViewHelper",
        structure::Layout => "LayoutViewHelper",
        structure::Render => "RenderViewHelper",
        structure::Section => "SectionViewHelper",
        structure::Slot => "SlotViewHelper",
        collection::Ceil => "CeilViewHelper",
        collection::Contains => "ContainsViewHelper",
        collection::Count => "CountViewHelper",
        collection::EndsWith => "EndsWithViewHelper",
        collection::First => "FirstViewHelper",
        collection::Flatten => "FlattenViewHelper",
        collection::Floor => "FloorViewHelper",
        collection::Join => "JoinViewHelper",
        collection::Last => "LastViewHelper",
        collection::Length => "LengthViewHelper",
        collection::Max => "MaxViewHelper",
        collection::Merge => "MergeViewHelper",
        collection::Min => "MinViewHelper",
        collection::Range => "RangeViewHelper",
        collection::Replace => "ReplaceViewHelper",
        collection::Round => "RoundViewHelper",
        collection::Shuffle => "ShuffleViewHelper",
        collection::Split => "SplitViewHelper",
        collection::StartsWith => "StartsWithViewHelper",
        format::Case => "Format\\CaseViewHelper",
        format::Cdata => "Format\\CdataViewHelper",
        format::Htmlspecialchars => "Format\\HtmlspecialcharsViewHelper",
        format::Json => "Format\\JsonViewHelper",
        format::Nl2br => "Format\\Nl2brViewHelper",
        format::Number => "Format\\NumberViewHelper",
        format::Printf => "Format\\PrintfViewHelper",
        format::Raw => "Format\\RawViewHelper",
        format::StripTags => "Format\\StripTagsViewHelper",
        format::Trim => "Format\\TrimViewHelper",
        format::Urlencode => "Format\\UrlencodeViewHelper",
    }
    register::<structure::Placeholder>(registry, crate::resolver::PLACEHOLDER_CLASS);
    register::<crate::component::ComponentAdapter>(registry, crate::component::ADAPTER_CLASS);
}

/// The message of the "registered with type array" checks of the collection ViewHelpers.
pub(crate) fn not_array(
    class: &str,
    argument: &str,
    expected: &str,
    value: &Value,
    code: i64,
) -> Exception {
    Exception::invalid_argument_value(
        format!(
            "The argument \"{argument}\" was registered with type \"{expected}\", but is of type \"{}\" in view helper \"{class}\".",
            php::debug_type(value)
        ),
        code,
    )
}

/// `$output .= $value`.
pub(crate) fn append(output: &mut Vec<u8>, value: &Value) -> Result<()> {
    output.extend_from_slice(&php::to_string(value)?);
    Ok(())
}
