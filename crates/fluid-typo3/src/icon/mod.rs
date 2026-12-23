//! The icon API of `typo3/cms-core` (`Classes/Imaging`): [`IconRegistry`], [`IconFactory`],
//! [`Icon`] with its markup, sizes, states and the icon providers.

mod factory;
mod provider;
mod registry;
mod svg;

use std::cell::RefCell;

pub use factory::{IconFactory, IconFactoryConfiguration};
pub use provider::IconProvider;
pub use registry::{IconConfiguration, IconOptions, IconRegistry, sysext_icon_definitions};

use crate::php::{hsc, implode_attributes};

/// `IconSize`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IconSize {
    Default,
    Small,
    Medium,
    Large,
    Mega,
    Overlay,
}

impl IconSize {
    pub const ALL: [IconSize; 6] = [
        IconSize::Default,
        IconSize::Small,
        IconSize::Medium,
        IconSize::Large,
        IconSize::Mega,
        IconSize::Overlay,
    ];

    /// `IconSize::tryFrom()`.
    pub fn try_from(value: &str) -> Option<Self> {
        Some(match value {
            "default" => Self::Default,
            "small" => Self::Small,
            "medium" => Self::Medium,
            "large" => Self::Large,
            "mega" => Self::Mega,
            "overlay" => Self::Overlay,
            _ => return None,
        })
    }

    pub fn value(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Small => "small",
            Self::Medium => "medium",
            Self::Large => "large",
            Self::Mega => "mega",
            Self::Overlay => "overlay",
        }
    }

    /// `getDimensions()`: width and height in pixels.
    pub fn dimensions(self) -> (i64, i64) {
        match self {
            Self::Default | Self::Small | Self::Overlay => (16, 16),
            Self::Medium => (32, 32),
            Self::Large => (48, 48),
            Self::Mega => (64, 64),
        }
    }
}

/// `IconState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IconState {
    Default,
    Disabled,
}

impl IconState {
    /// `IconState::tryFrom()`.
    pub fn try_from(value: &str) -> Option<Self> {
        match value {
            "default" => Some(Self::Default),
            "disabled" => Some(Self::Disabled),
            _ => None,
        }
    }

    pub fn value(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Disabled => "disabled",
        }
    }
}

/// The alternative markup a provider prepares under the identifier "inline".
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum InlineMarkup {
    Markup(String),
    /// The sanitized contents of an SVG file.
    SanitizedSvg(std::path::PathBuf),
}

/// `Icon`: identifier, size, state, overlay and the markup its provider prepared. The factory
/// shares instances through its runtime cache, so a title set on one is seen by later users,
/// like upstream.
#[derive(Debug)]
pub struct Icon {
    identifier: String,
    title: RefCell<Option<String>>,
    overlay: Option<std::rc::Rc<Icon>>,
    size: std::cell::Cell<IconSize>,
    spinning: bool,
    bidi: bool,
    state: IconState,
    markup: String,
    inline: Option<InlineMarkup>,
}

/// `Icon::MARKUP_IDENTIFIER_INLINE` of the providers.
pub const MARKUP_IDENTIFIER_INLINE: &str = "inline";

impl Icon {
    pub fn identifier(&self) -> &str {
        &self.identifier
    }

    pub fn title(&self) -> Option<String> {
        self.title.borrow().clone()
    }

    /// `setTitle()`.
    pub fn set_title(&self, title: Option<&str>) {
        *self.title.borrow_mut() = title.map(str::to_string);
    }

    pub fn overlay_icon(&self) -> Option<&Icon> {
        self.overlay.as_deref()
    }

    pub fn size(&self) -> IconSize {
        self.size.get()
    }

    /// `setSize()`: changes the size class of the shared instance; the markup keeps the
    /// dimensions it was prepared with, like upstream.
    pub fn set_size(&self, size: IconSize) {
        self.size.set(size);
    }

    pub fn state(&self) -> IconState {
        self.state
    }

    pub fn is_spinning(&self) -> bool {
        self.spinning
    }

    pub fn is_bidi(&self) -> bool {
        self.bidi
    }

    /// `getDimension()`.
    pub fn dimension(&self) -> (i64, i64) {
        self.size.get().dimensions()
    }

    /// `getMarkup()`.
    pub fn markup(&self, alternative: Option<&str>) -> crate::Result<String> {
        if alternative == Some(MARKUP_IDENTIFIER_INLINE) {
            match &self.inline {
                Some(InlineMarkup::Markup(markup)) => return Ok(markup.clone()),
                Some(InlineMarkup::SanitizedSvg(file)) => {
                    let Ok(contents) = std::fs::read_to_string(file) else {
                        return Ok(String::new());
                    };
                    return svg::inline_markup(&contents).ok_or_else(|| {
                        crate::unsupported(format!(
                            "inline markup of the SVG icon \"{}\" ({}) needs the SVG sanitizer",
                            self.identifier,
                            file.display()
                        ))
                    });
                }
                None => {}
            }
        }
        Ok(self.markup.clone())
    }

    /// `render()`.
    pub fn render(&self, alternative: Option<&str>) -> crate::Result<String> {
        let overlay = match &self.overlay {
            Some(overlay) => format!(
                "<span class=\"icon-overlay icon-{}\">{}</span>",
                hsc(&overlay.identifier),
                overlay.markup(None)?
            ),
            None => String::new(),
        };
        Ok(self
            .wrapped_icon(alternative)?
            .replace("{overlayMarkup}", &overlay))
    }

    fn wrapped_icon(&self, alternative: Option<&str>) -> crate::Result<String> {
        let mut classes = vec![
            "t3js-icon".to_string(),
            "icon".to_string(),
            format!("icon-size-{}", self.size.get().value()),
            format!("icon-state-{}", hsc(self.state.value())),
            format!("icon-{}", self.identifier),
        ];
        if self.spinning {
            classes.push("icon-spin".into());
        }
        if self.bidi {
            classes.push("icon-bidi".into());
        }
        let attributes = [
            ("title", self.title().unwrap_or_default()),
            ("class", classes.join(" ")),
            ("data-identifier", self.identifier.clone()),
            ("aria-hidden", "true".to_string()),
        ];
        Ok([
            format!("<span {}>", implode_attributes(&attributes, true)),
            "\t<span class=\"icon-markup\">".to_string(),
            self.markup(alternative)?,
            "\t</span>".to_string(),
            "\t{overlayMarkup}".to_string(),
            "</span>".to_string(),
        ]
        .join("\n"))
    }
}
