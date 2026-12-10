//! TYPO3's ViewHelpers: `TYPO3\CMS\Fluid\ViewHelpers` (`f:`), `TYPO3\CMS\Core\ViewHelpers`
//! (`core:`) and `TYPO3\CMS\Backend\ViewHelpers` (`be:`). Classes this port leaves out are
//! registered as stubs that fail with [`crate::unsupported`] when rendered, so that names
//! resolve to the same classes as upstream.

use std::rc::Rc;

use typo3_fluid::view_helper::ArgumentDefinitions;
use typo3_fluid::{Invocation, ViewHelper, ViewHelperRegistry};
use typo3_php::{Key, Value};

use crate::Result;
use crate::context::{Request, Services};
use crate::messaging::Severity;

mod asset;
mod backend;
mod be;
mod core;
mod form;
mod format;
mod link;
mod misc;
mod security;
mod translate;

pub const FLUID: &str = "TYPO3\\CMS\\Fluid\\ViewHelpers\\";
pub const CORE: &str = "TYPO3\\CMS\\Core\\ViewHelpers\\";
pub const BACKEND: &str = "TYPO3\\CMS\\Backend\\ViewHelpers\\";

macro_rules! class {
    ($name:expr) => {
        fn class_name(&self) -> &str {
            $name
        }

        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    };
}
pub(crate) use class;

/// The registry of the standalone ViewHelpers plus TYPO3's.
pub fn registry() -> Rc<ViewHelperRegistry> {
    let registry = ViewHelperRegistry::standalone();
    register(&registry);
    registry
}

fn add<V: ViewHelper + Default + 'static>(registry: &ViewHelperRegistry, class: &str) {
    registry.register(class, || Rc::new(V::default()) as Rc<dyn ViewHelper>);
}

/// Registers TYPO3's ViewHelpers and the stubs of the unported ones.
pub fn register(registry: &ViewHelperRegistry) {
    macro_rules! all {
        ($prefix:expr; $($module:ident :: $type:ident => $name:literal,)*) => {
            $(add::<$module::$type>(registry, &format!("{}{}", $prefix, $name));)*
        };
    }
    all! { FLUID;
        asset::Css => "Asset\\CssViewHelper",
        asset::Module => "Asset\\ModuleViewHelper",
        asset::Script => "Asset\\ScriptViewHelper",
        asset::StyleAttr => "Asset\\StyleAttrViewHelper",
        asset::FooterData => "Page\\FooterDataViewHelper",
        asset::HeaderData => "Page\\HeaderDataViewHelper",
        asset::Meta => "Page\\MetaViewHelper",
        asset::Title => "Page\\TitleViewHelper",
        be::Infobox => "Be\\InfoboxViewHelper",
        be::Link => "Be\\LinkViewHelper",
        be::Uri => "Be\\UriViewHelper",
        be::ActionMenu => "Be\\Menus\\ActionMenuViewHelper",
        be::ActionMenuItem => "Be\\Menus\\ActionMenuItemViewHelper",
        be::ActionMenuItemGroup => "Be\\Menus\\ActionMenuItemGroupViewHelper",
        be::PageRenderer => "Be\\PageRendererViewHelper",
        security::BeIfAuthenticated => "Be\\Security\\IfAuthenticatedViewHelper",
        security::BeIfHasRole => "Be\\Security\\IfHasRoleViewHelper",
        security::IfAuthenticated => "Security\\IfAuthenticatedViewHelper",
        security::IfHasRole => "Security\\IfHasRoleViewHelper",
        security::Nonce => "Security\\NonceViewHelper",
        security::Feature => "FeatureViewHelper",
        format::Bytes => "Format\\BytesViewHelper",
        format::Crop => "Format\\CropViewHelper",
        format::Currency => "Format\\CurrencyViewHelper",
        format::Date => "Format\\DateViewHelper",
        format::HtmlentitiesDecode => "Format\\HtmlentitiesDecodeViewHelper",
        format::Htmlentities => "Format\\HtmlentitiesViewHelper",
        format::Html => "Format\\HtmlViewHelper",
        format::Padding => "Format\\PaddingViewHelper",
        form::Button => "Form\\ButtonViewHelper",
        form::Checkbox => "Form\\CheckboxViewHelper",
        form::Form => "FormViewHelper",
        form::Hidden => "Form\\HiddenViewHelper",
        form::Optgroup => "Form\\Select\\OptgroupViewHelper",
        form::Option => "Form\\Select\\OptionViewHelper",
        form::Password => "Form\\PasswordViewHelper",
        form::Radio => "Form\\RadioViewHelper",
        form::Submit => "Form\\SubmitViewHelper",
        form::Textarea => "Form\\TextareaViewHelper",
        form::Textfield => "Form\\TextfieldViewHelper",
        form::Upload => "Form\\UploadViewHelper",
        link::LinkEmail => "Link\\EmailViewHelper",
        link::LinkExternal => "Link\\ExternalViewHelper",
        link::LinkPage => "Link\\PageViewHelper",
        link::LinkTypolink => "Link\\TypolinkViewHelper",
        link::UriExternal => "Uri\\ExternalViewHelper",
        link::UriPage => "Uri\\PageViewHelper",
        link::UriResource => "Uri\\ResourceViewHelper",
        link::UriTypolink => "Uri\\TypolinkViewHelper",
        link::Resource => "ResourceViewHelper",
        misc::CObject => "CObjectViewHelper",
        misc::Debug => "DebugViewHelper",
        misc::DebugRender => "Debug\\RenderViewHelper",
        misc::FlashMessages => "FlashMessagesViewHelper",
        misc::Render => "RenderViewHelper",
        translate::Translate => "TranslateViewHelper",
    }
    all! { CORE;
        core::Icon => "IconViewHelper",
        core::IconForRecord => "IconForRecordViewHelper",
        core::IconForResource => "IconForResourceViewHelper",
        core::NormalizedUrl => "NormalizedUrlViewHelper",
    }
    all! { BACKEND;
        backend::Avatar => "AvatarViewHelper",
        backend::LanguageColumn => "LanguageColumnViewHelper",
        backend::DocumentationLink => "Link\\DocumentationViewHelper",
        backend::EditRecordLink => "Link\\EditRecordViewHelper",
        backend::NewRecordLink => "Link\\NewRecordViewHelper",
        backend::EditRecordUri => "Uri\\EditRecordViewHelper",
        backend::NewRecordUri => "Uri\\NewRecordViewHelper",
        backend::ModuleLink => "ModuleLinkViewHelper",
        backend::MfaIfHasState => "Mfa\\IfHasStateViewHelper",
        backend::ToolbarAttributes => "Toolbar\\AttributesViewHelper",
        backend::ToolbarIfHasDropdown => "Toolbar\\IfHasDropdownViewHelper",
        backend::IsArray => "Type\\IsArrayViewHelper",
    }
    for severity in [
        Severity::Notice,
        Severity::Info,
        Severity::Ok,
        Severity::Warning,
        Severity::Error,
    ] {
        typo3_fluid::view_helpers::register_constant(
            &format!("{}::{}", crate::messaging::SEVERITY_CLASS, severity.name()),
            Value::object(severity),
        );
    }
    for (name, value) in [
        ("UNKNOWN", 0),
        ("TEXT", 1),
        ("IMAGE", 2),
        ("AUDIO", 3),
        ("VIDEO", 4),
        ("APPLICATION", 5),
    ] {
        let class = "TYPO3\\CMS\\Core\\Resource\\FileType";
        typo3_fluid::view_helpers::register_constant(
            &format!("{class}::{name}"),
            Value::object(crate::php::EnumCase {
                class,
                name,
                value: Value::Int(value),
            }),
        );
    }
    for (class, reason) in UNSUPPORTED {
        registry.register(class, move || {
            Rc::new(Unsupported { class, reason }) as Rc<dyn ViewHelper>
        });
    }
}

/// The ViewHelper classes left out, with the reason.
pub const UNSUPPORTED: &[(&str, &str)] = &[
    (
        "TYPO3\\CMS\\Fluid\\ViewHelpers\\Be\\PageInfoViewHelper",
        "BackendUtility::readPageAccess() and the context menu",
    ),
    (
        "TYPO3\\CMS\\Fluid\\ViewHelpers\\Be\\PagePathViewHelper",
        "BackendUtility::readPageAccess() and page permissions",
    ),
    (
        "TYPO3\\CMS\\Fluid\\ViewHelpers\\Be\\TableListViewHelper",
        "DatabaseRecordList",
    ),
    (
        "TYPO3\\CMS\\Fluid\\ViewHelpers\\Form\\CountrySelectViewHelper",
        "the country provider and Extbase forms",
    ),
    (
        "TYPO3\\CMS\\Fluid\\ViewHelpers\\Form\\SelectViewHelper",
        "Extbase forms (options of domain objects)",
    ),
    (
        "TYPO3\\CMS\\Fluid\\ViewHelpers\\Form\\UploadDeleteCheckboxViewHelper",
        "FAL file references",
    ),
    (
        "TYPO3\\CMS\\Fluid\\ViewHelpers\\Form\\ValidationResultsViewHelper",
        "Extbase validation results",
    ),
    (
        "TYPO3\\CMS\\Fluid\\ViewHelpers\\Image\\SrcsetViewHelper",
        "FAL and image processing",
    ),
    (
        "TYPO3\\CMS\\Fluid\\ViewHelpers\\ImageViewHelper",
        "FAL and image processing",
    ),
    (
        "TYPO3\\CMS\\Fluid\\ViewHelpers\\MediaViewHelper",
        "FAL and file renderers",
    ),
    (
        "TYPO3\\CMS\\Fluid\\ViewHelpers\\Uri\\ImageViewHelper",
        "FAL and image processing",
    ),
    (
        "TYPO3\\CMS\\Fluid\\ViewHelpers\\Link\\FileViewHelper",
        "FAL",
    ),
    (
        "TYPO3\\CMS\\Fluid\\ViewHelpers\\Link\\ActionViewHelper",
        "the Extbase UriBuilder",
    ),
    (
        "TYPO3\\CMS\\Fluid\\ViewHelpers\\Uri\\ActionViewHelper",
        "the Extbase UriBuilder",
    ),
    (
        "TYPO3\\CMS\\Fluid\\ViewHelpers\\Render\\ContentAreaViewHelper",
        "the record and content area rendering of the frontend",
    ),
    (
        "TYPO3\\CMS\\Fluid\\ViewHelpers\\Render\\RecordViewHelper",
        "the record rendering of the frontend",
    ),
    (
        "TYPO3\\CMS\\Fluid\\ViewHelpers\\Render\\TextViewHelper",
        "record objects and parseFunc",
    ),
    (
        "TYPO3\\CMS\\Fluid\\ViewHelpers\\Sanitize\\HtmlViewHelper",
        "typo3/html-sanitizer",
    ),
    (
        "TYPO3\\CMS\\Fluid\\ViewHelpers\\Transform\\HtmlViewHelper",
        "the HTML transformer with typolink",
    ),
    (
        "TYPO3\\CMS\\Backend\\ViewHelpers\\LoginLogoViewHelper",
        "the extension configuration of the login logo",
    ),
    (
        "TYPO3\\CMS\\Backend\\ViewHelpers\\ThumbnailViewHelper",
        "FAL and image processing",
    ),
    (
        "TYPO3\\CMS\\Backend\\ViewHelpers\\TypoScript\\FineDiffViewHelper",
        "the DiffUtility",
    ),
];

/// A ViewHelper class this port leaves out: any arguments parse, rendering fails.
struct Unsupported {
    class: &'static str,
    reason: &'static str,
}

impl ViewHelper for Unsupported {
    fn class_name(&self) -> &str {
        self.class
    }

    fn validate_additional_arguments(
        &self,
        _node: &typo3_fluid::node::ViewHelperNode,
        _arguments: &[Key],
    ) -> Result<()> {
        Ok(())
    }

    fn render(&self, _this: &Invocation) -> Result<Value> {
        Err(crate::unsupported(format!(
            "{}: needs {}",
            self.class, self.reason
        )))
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

pub(crate) fn services(this: &Invocation) -> Result<Rc<Services>> {
    Services::of(&this.rendering_context())
}

pub(crate) fn request(this: &Invocation) -> Option<Rc<Request>> {
    crate::context::request_of(&this.rendering_context())
}

/// `(string)$value`.
pub(crate) fn string(value: &Value) -> Result<String> {
    crate::php::value_to_string(value)
}

/// The argument as string, `None` when it is null.
pub(crate) fn arg_opt_string(this: &Invocation, name: &str) -> Result<Option<String>> {
    let value = this.argument(name);
    if value.is_null() {
        Ok(None)
    } else {
        string(&value).map(Some)
    }
}

/// `registerArgument()` shorthand.
pub(crate) fn arg(
    arguments: &mut ArgumentDefinitions,
    name: &str,
    type_: &str,
    description: &str,
) -> Result<()> {
    arguments.register(typo3_fluid::ArgumentDefinition::new(
        name,
        type_,
        description,
    ))?;
    Ok(())
}

/// `registerArgument()` with a default value.
pub(crate) fn arg_default(
    arguments: &mut ArgumentDefinitions,
    name: &str,
    type_: &str,
    description: &str,
    default: impl Into<Value>,
) -> Result<()> {
    arguments.register(
        typo3_fluid::ArgumentDefinition::new(name, type_, description).default(default),
    )?;
    Ok(())
}

/// `registerArgument()` of a required argument.
pub(crate) fn arg_required(
    arguments: &mut ArgumentDefinitions,
    name: &str,
    type_: &str,
    description: &str,
) -> Result<()> {
    arguments
        .register(typo3_fluid::ArgumentDefinition::new(name, type_, description).required())?;
    Ok(())
}

/// An exception of a ViewHelper (`TYPO3Fluid\Fluid\Core\ViewHelper\Exception`).
pub(crate) fn runtime(message: impl Into<String>, code: i64) -> crate::Exception {
    crate::Exception::new("RuntimeException", message, code)
}
