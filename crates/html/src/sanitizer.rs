//! `DefaultSanitizerBuilder`, `PreviewSanitizerBuilder`, `I18nSanitizerBuilder`,
//! `SanitizerBuilderFactory`, `SanitizerInitiator` and `Visitor\UnwrapTagVisitor`.

use std::rc::Rc;

use typo3_html_sanitizer::behavior::{ClosureAttrValue, ClosureHandler, RegExpAttrValue};
use typo3_html_sanitizer::dom::{Document, NodeId};
use typo3_html_sanitizer::{
    Attr, AttrValue, Behavior, CommonBuilder, CommonVisitor, Context, NodeBehavior, NodeHandler,
    Sanitizer, Tag, UriAttrValueBuilder, Visitor,
};

use crate::Error;
use crate::utility;

/// What the closure of `DefaultSanitizerBuilder` reads besides the value: the request
/// (`$GLOBALS['TYPO3_REQUEST']` with its normalized parameters) and the allowed absolute
/// paths.
#[derive(Debug, Clone, Default)]
pub struct RequestContext {
    /// `NormalizedParams::getRequestHost()`, e.g. "https://example.org"; `None` without
    /// request, which makes the check throw.
    pub request_host: Option<Vec<u8>>,
    /// `Environment::getProjectPath()`.
    pub project_path: Vec<u8>,
    /// `$GLOBALS['TYPO3_CONF_VARS']['BE']['lockRootPath']`.
    pub lock_root_paths: Vec<Vec<u8>>,
}

/// `BuilderInterface`.
pub trait SanitizerBuilder {
    fn build(&self) -> Result<Sanitizer, Error>;
}

/// The value check `DefaultSanitizerBuilder` adds to `href` and `src`: URLs on the current
/// host or absolute paths inside the project.
fn is_on_current_host(context: &RequestContext, value: &[u8]) -> Result<bool, Error> {
    let Some(request_host) = &context.request_host else {
        return Err(Error::exception(
            "RuntimeException",
            1775675289,
            "DefaultSanitizerBuilder requires an active PSR-7 request with normalizedParams attribute.",
        ));
    };
    Ok(
        (utility::is_valid_url(value)? && utility::is_on_current_host(value, request_host))
            || (utility::is_absolute_path(value)
                && utility::is_allowed_abs_path(
                    value,
                    &context.project_path,
                    &context.lock_root_paths,
                )),
    )
}

/// `DefaultSanitizerBuilder`: the common builder with TYPO3 URIs, local URLs and `style`;
/// `<svg>` elements go through `SvgSanitizer` upstream, which is not ported.
#[derive(Clone)]
pub struct DefaultSanitizerBuilder {
    common: CommonBuilder,
}

impl DefaultSanitizerBuilder {
    pub fn new(context: RequestContext) -> Self {
        let mut common = CommonBuilder::new();
        let context = Rc::new(context);
        let on_current_host: Rc<dyn AttrValue> = Rc::new(ClosureAttrValue::new(move |value| {
            is_on_current_host(&context, value).map_err(Into::into)
        }));
        let typo3_uri: Rc<dyn AttrValue> = Rc::new(RegExpAttrValue::new("#^t3://#"));
        common.src_attr.add_values_mut([on_current_host.clone()]);
        common
            .href_attr
            .add_values_mut([on_current_host, typo3_uri]);
        common.global_attrs.push(Attr::new("style"));
        Self { common }
    }

    pub fn create_behavior(&self) -> Result<Behavior, Error> {
        let svg = NodeHandler::new(
            NodeBehavior::from(Tag::new("svg", 0)?),
            Rc::new(ClosureHandler::new(|_, dom_node, _, _, _| {
                if dom_node.is_none() {
                    return Ok(None);
                }
                Err(typo3_html_sanitizer::Error::unsupported(
                    "<svg> in rich text: SvgSanitizer (enshrined/svg-sanitize) is not ported",
                ))
            })),
            0,
        );
        Ok(self
            .common
            .create_behavior()?
            .with_name("default")
            .with_nodes([NodeBehavior::from(svg)])?)
    }
}

impl SanitizerBuilder for DefaultSanitizerBuilder {
    fn build(&self) -> Result<Sanitizer, Error> {
        let behavior = Rc::new(self.create_behavior()?);
        let visitor = CommonVisitor::new(behavior.clone());
        Ok(Sanitizer::new(behavior, vec![Box::new(visitor)]))
    }
}

/// `PreviewSanitizerBuilder`: the common behavior, links and headlines unwrapped.
#[derive(Clone, Default)]
pub struct PreviewSanitizerBuilder;

impl SanitizerBuilder for PreviewSanitizerBuilder {
    fn build(&self) -> Result<Sanitizer, Error> {
        let behavior = Rc::new(CommonBuilder::new().create_behavior()?);
        let visitor = CommonVisitor::new(behavior.clone());
        Ok(Sanitizer::new(
            behavior,
            vec![Box::new(visitor), Box::new(UnwrapTagVisitor)],
        ))
    }
}

/// `CommonBuilder` as builder of the factory.
impl SanitizerBuilder for CommonBuilder {
    fn build(&self) -> Result<Sanitizer, Error> {
        Ok(CommonBuilder::build(self)?)
    }
}

/// `I18nSanitizerBuilder`: a few inline tags for language labels.
#[derive(Clone, Default)]
pub struct I18nSanitizerBuilder;

impl SanitizerBuilder for I18nSanitizerBuilder {
    fn build(&self) -> Result<Sanitizer, Error> {
        let mut global_attrs: Vec<Attr> = ["class", "role", "tabindex", "title"]
            .into_iter()
            .map(Attr::new)
            .collect();
        global_attrs.push(Attr::with_flags_new("aria-", Attr::NAME_PREFIX));
        global_attrs.push(Attr::with_flags_new("data-", Attr::NAME_PREFIX));
        let http = UriAttrValueBuilder::new().allow_schemes(&["http", "https"]);
        let tag = |name: &str, flags: i32| -> Result<Tag, Error> {
            Ok(Tag::new(name, flags)?.add_attrs(global_attrs.clone())?)
        };
        let behavior = Behavior::new().with_tags([
            tag("a", Tag::ALLOW_CHILDREN)?
                .add_attrs([Attr::new("rel"), Attr::new("target")])?
                .add_attrs([Attr::new("href").with_values(http.get_values())])?,
            tag("b", Tag::ALLOW_CHILDREN)?,
            tag("br", 0)?,
            tag("div", Tag::ALLOW_CHILDREN)?,
            tag("em", Tag::ALLOW_CHILDREN)?,
            tag("i", Tag::ALLOW_CHILDREN)?,
            tag("li", Tag::ALLOW_CHILDREN)?,
            tag("span", Tag::ALLOW_CHILDREN)?,
            tag("strong", Tag::ALLOW_CHILDREN)?,
            tag("ul", Tag::ALLOW_CHILDREN)?,
        ])?;
        let behavior = Rc::new(behavior);
        let visitor = CommonVisitor::new(behavior.clone());
        Ok(Sanitizer::new(behavior, vec![Box::new(visitor)]))
    }
}

pub const DEFAULT_SANITIZER_BUILDER: &str = "TYPO3\\CMS\\Core\\Html\\DefaultSanitizerBuilder";
pub const PREVIEW_SANITIZER_BUILDER: &str = "TYPO3\\CMS\\Core\\Html\\PreviewSanitizerBuilder";
pub const I18N_SANITIZER_BUILDER: &str = "TYPO3\\CMS\\Core\\Html\\I18nSanitizerBuilder";
pub const COMMON_BUILDER: &str = "TYPO3\\HtmlSanitizer\\Builder\\CommonBuilder";

/// The builder of a class name, `None` for classes the port does not know.
pub fn builder_of_class(
    class: &str,
    context: &RequestContext,
) -> Option<Box<dyn SanitizerBuilder>> {
    let class = class.trim_start_matches('\\');
    if class.eq_ignore_ascii_case(DEFAULT_SANITIZER_BUILDER) {
        Some(Box::new(DefaultSanitizerBuilder::new(context.clone())))
    } else if class.eq_ignore_ascii_case(PREVIEW_SANITIZER_BUILDER) {
        Some(Box::new(PreviewSanitizerBuilder))
    } else if class.eq_ignore_ascii_case(I18N_SANITIZER_BUILDER) {
        Some(Box::new(I18nSanitizerBuilder))
    } else if class.eq_ignore_ascii_case(COMMON_BUILDER) {
        Some(Box::new(CommonBuilder::new()))
    } else {
        None
    }
}

/// `SanitizerBuilderFactory` with `$GLOBALS['TYPO3_CONF_VARS']['SYS']['htmlSanitizer']`.
#[derive(Debug, Clone)]
pub struct SanitizerBuilderFactory {
    /// Identifier → class name.
    pub presets: Vec<(String, String)>,
    pub context: RequestContext,
}

impl SanitizerBuilderFactory {
    /// The presets of `DefaultConfiguration.php`.
    pub fn with_default_presets(context: RequestContext) -> Self {
        Self {
            presets: vec![
                ("default".into(), DEFAULT_SANITIZER_BUILDER.into()),
                ("preview".into(), PREVIEW_SANITIZER_BUILDER.into()),
                ("i18n".into(), I18N_SANITIZER_BUILDER.into()),
            ],
            context,
        }
    }

    pub fn build(&self, identifier: &str) -> Result<Box<dyn SanitizerBuilder>, Error> {
        let Some((_, class)) = self
            .presets
            .iter()
            .find(|(name, class)| name == identifier && !class.is_empty() && class != "0")
        else {
            return Err(Error::exception(
                "LogicException",
                1624876139,
                format!("Undefined `htmlSanitizer` identifier `{identifier}`"),
            ));
        };
        builder_of_class(class, &self.context)
            .ok_or_else(|| Error::unsupported(format!("HTML sanitizer builder class {class}")))
    }
}

/// `SanitizerInitiator`: the origin of a sanitization, used for logging upstream.
pub fn sanitizer_initiator(trace: &str) -> String {
    trace.to_string()
}

/// `Visitor\UnwrapTagVisitor`: `<a>` and `<h1>`…`<h6>` are replaced by their (already
/// sanitized) children.
pub struct UnwrapTagVisitor;

const UNWRAP_TAGS: [&[u8]; 7] = [b"a", b"h1", b"h2", b"h3", b"h4", b"h5", b"h6"];

impl Visitor for UnwrapTagVisitor {
    fn leave_node(
        &self,
        doc: &mut Document,
        node: NodeId,
        _context: &Context,
    ) -> Result<Option<NodeId>, typo3_html_sanitizer::Error> {
        if !doc.is_element(node)
            || !UNWRAP_TAGS.contains(&doc.tag_name(node).to_ascii_lowercase().as_slice())
        {
            return Ok(Some(node));
        }
        let Some(parent) = doc.parent(node) else {
            return Ok(None);
        };
        while let Some(child) = doc.first_child(node) {
            doc.insert_before(parent, child, Some(node));
        }
        Ok(None)
    }
}
