//! `Builder\CommonBuilder` and `Behavior\Attr\UriAttrValueBuilder`.

use std::rc::Rc;

use crate::Error;
use crate::behavior::{Attr, AttrValue, Behavior, RegExpAttrValue, Tag};
use crate::sanitizer::Sanitizer;
use crate::visitor::CommonVisitor;

/// `UriAttrValueBuilder`: regular expressions for local, scheme-less, scheme and `data:` URIs.
#[derive(Default, Clone)]
pub struct UriAttrValueBuilder {
    allow_local: bool,
    allow_scheme_less: bool,
    allow_schemes: Vec<String>,
    allow_data_media_types: Vec<String>,
}

/// `array_merge($existing, array_diff_assoc($new, array_unique($existing)))`: new items at
/// positions beyond the existing list or different from the existing item there.
fn merge_diff_assoc(existing: &mut Vec<String>, new: &[&str]) {
    let mut unique: Vec<(usize, &String)> = Vec::new();
    for (index, item) in existing.iter().enumerate() {
        if !unique.iter().any(|(_, seen)| *seen == item) {
            unique.push((index, item));
        }
    }
    let differences: Vec<String> = new
        .iter()
        .enumerate()
        .filter(|(index, item)| {
            !unique
                .iter()
                .any(|(position, existing)| position == index && existing.as_str() == **item)
        })
        .map(|(_, item)| item.to_string())
        .collect();
    existing.extend(differences);
}

impl UriAttrValueBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn allow_local(mut self, allow: bool) -> Self {
        self.allow_local = allow;
        self
    }

    pub fn allow_scheme_less(mut self, allow: bool) -> Self {
        self.allow_scheme_less = allow;
        self
    }

    pub fn allow_schemes(mut self, schemes: &[&str]) -> Self {
        merge_diff_assoc(&mut self.allow_schemes, schemes);
        self
    }

    pub fn allow_data_media_types(mut self, types: &[&str]) -> Self {
        merge_diff_assoc(&mut self.allow_data_media_types, types);
        self
    }

    pub fn get_values(&self) -> Vec<Rc<dyn AttrValue>> {
        let quote = |value: &String| -> String {
            String::from_utf8_lossy(&typo3_php::pcre::preg_quote(value.as_bytes(), Some(b'#')))
                .into_owned()
        };
        let mut values: Vec<Rc<dyn AttrValue>> = Vec::new();
        if self.allow_local {
            values.push(Rc::new(RegExpAttrValue::new("#^(/(?!/)|[^/:][^:]*$)#")));
        }
        if self.allow_scheme_less {
            values.push(Rc::new(RegExpAttrValue::new("#^//.#")));
        }
        if !self.allow_schemes.is_empty() {
            let schemes: Vec<String> = self.allow_schemes.iter().map(quote).collect();
            values.push(Rc::new(RegExpAttrValue::new(format!(
                "#^({}):#i",
                schemes.join("|")
            ))));
        }
        if !self.allow_data_media_types.is_empty() {
            let types: Vec<String> = self.allow_data_media_types.iter().map(quote).collect();
            values.push(Rc::new(RegExpAttrValue::new(format!(
                "#^data:(?:{})/[^;,]+(?:;(?:base64)?)?,#",
                types.join("|")
            ))));
        }
        values
    }
}

/// `CommonBuilder`. The attributes shared by the tags are fields, so that builders extending it
/// (TYPO3's `DefaultSanitizerBuilder`) can add values or attributes before the behavior is
/// created.
#[derive(Clone)]
pub struct CommonBuilder {
    pub global_attrs: Vec<Attr>,
    pub href_attr: Attr,
    pub src_attr: Attr,
}

impl Default for CommonBuilder {
    fn default() -> Self {
        Self::new()
    }
}

fn create_attrs(names: &[&str]) -> Vec<Attr> {
    names.iter().map(|name| Attr::new(name)).collect()
}

impl CommonBuilder {
    pub fn new() -> Self {
        let href = UriAttrValueBuilder::new()
            .allow_local(true)
            .allow_schemes(&["http", "https", "mailto", "tel"])
            .allow_schemes(&[
                "afp", "file", "ftp", "git", "nfs", "s3", "sftp", "smb", "svn",
            ])
            .allow_schemes(&["geo", "maps", "news", "snews", "spotify", "vnc", "webcal"])
            .allow_schemes(&[
                "facetime", "irc", "ircs", "jabber", "skype", "slack", "sms", "xmpp",
            ])
            .allow_schemes(&["mid"]);
        let src = UriAttrValueBuilder::new()
            .allow_local(true)
            .allow_schemes(&["http", "https"])
            .allow_schemes(&["cid"])
            .allow_data_media_types(&["audio", "image", "video"]);
        Self {
            global_attrs: Self::create_global_attrs(),
            href_attr: Attr::new("href").add_values(href.get_values()),
            src_attr: Attr::new("src").add_values(src.get_values()),
        }
    }

    fn create_global_attrs() -> Vec<Attr> {
        let mut attrs = create_attrs(&[
            "class",
            "id",
            "dir",
            "lang",
            "nonce",
            "xml:lang",
            "itemid",
            "itemprop",
            "itemref",
            "itemscope",
            "itemtype",
            "role",
            "tabindex",
            "title",
            "translate",
        ]);
        attrs.push(Attr::with_flags_new("aria-", Attr::NAME_PREFIX));
        attrs.push(Attr::with_flags_new("data-", Attr::NAME_PREFIX));
        attrs
    }

    /// `build()`: the behavior with a `CommonVisitor`.
    pub fn build(&self) -> Result<Sanitizer, Error> {
        let behavior = Rc::new(self.create_behavior()?);
        let visitor = CommonVisitor::new(behavior.clone());
        Ok(Sanitizer::new(behavior, vec![Box::new(visitor)]))
    }

    pub fn create_behavior(&self) -> Result<Behavior, Error> {
        Behavior::new()
            .with_flags(
                Behavior::ENCODE_INVALID_TAG
                    | Behavior::REMOVE_UNEXPECTED_CHILDREN
                    | Behavior::ENCODE_INVALID_PROCESSING_INSTRUCTION,
            )
            .with_name("common")
            .with_tags(self.create_basic_tags()?)?
            .with_tags(self.create_media_tags()?)?
            .with_tags(self.create_table_tags()?)
    }

    fn tag(&self, name: &str, flags: i32) -> Result<Tag, Error> {
        Tag::new(name, flags)?.add_attrs(self.global_attrs.clone())
    }

    fn create_basic_tags(&self) -> Result<Vec<Tag>, Error> {
        let names = [
            "address",
            "article",
            "aside",
            "footer",
            "header",
            "h1",
            "h2",
            "h3",
            "h4",
            "h5",
            "h6",
            "main",
            "nav",
            "section",
            "blockquote",
            "dd",
            "div",
            "dl",
            "dt",
            "figcaption",
            "figure",
            "li",
            "ol",
            "p",
            "pre",
            "ul",
            "a",
            "abbr",
            "b",
            "bdi",
            "bdo",
            "cite",
            "code",
            "data",
            "dfn",
            "em",
            "i",
            "kbd",
            "mark",
            "q",
            "rb",
            "rp",
            "rt",
            "rtc",
            "ruby",
            "s",
            "samp",
            "small",
            "span",
            "strong",
            "sub",
            "sup",
            "time",
            "u",
            "var",
            "wbr",
            "del",
            "ins",
            "button",
            "datalist",
            "label",
            "legend",
            "meter",
            "output",
            "progress",
            "details",
            "dialog",
            "menu",
            "summary",
            "acronym",
            "big",
            "center",
            "font",
            "nobr",
            "strike",
            "tt",
        ];
        let mut tags: indexmap::IndexMap<&str, Tag> = indexmap::IndexMap::new();
        for name in names {
            tags.insert(name, self.tag(name, Tag::ALLOW_CHILDREN)?);
        }
        let mut a_attrs = vec![self.href_attr.clone()];
        a_attrs.extend(create_attrs(&[
            "download",
            "hreflang",
            "ping",
            "rel",
            "referrerpolicy",
            "target",
            "type",
            "charset",
            "name",
            "rev",
        ]));
        let a = tags
            .get("a")
            .expect("declared")
            .clone()
            .add_attrs(a_attrs)?;
        *tags.get_mut("a").expect("declared") = a;
        tags.insert("br", self.tag("br", 0)?);
        tags.insert("hr", self.tag("hr", 0)?);
        self.extend(&mut tags, "label", &["for"])?;
        self.extend(&mut tags, "li", &["value", "type"])?;
        let meta = self
            .tag("meta", Tag::PURGE_WITHOUT_ATTRS)?
            .add_attrs([Attr::new("content")
                .add_values([Rc::new(RegExpAttrValue::new(r"#^[\w]*$#")) as Rc<dyn AttrValue>])])?;
        tags.insert("meta", meta);
        self.extend(&mut tags, "ol", &["reversed", "start", "type"])?;
        self.extend(&mut tags, "font", &["color", "face", "size"])?;
        Ok(tags.into_values().collect())
    }

    fn extend(
        &self,
        tags: &mut indexmap::IndexMap<&str, Tag>,
        name: &str,
        attrs: &[&str],
    ) -> Result<(), Error> {
        let tag = tags.get(name).expect("declared").clone();
        let tag = tag.add_attrs(create_attrs(attrs))?;
        *tags.get_mut(name).expect("declared") = tag;
        Ok(())
    }

    fn create_media_tags(&self) -> Result<Vec<Tag>, Error> {
        let with_src = |name: &str, flags: i32, attrs: &[&str]| -> Result<Tag, Error> {
            let mut first = vec![self.src_attr.clone()];
            first.extend(self.global_attrs.clone());
            Tag::new(name, flags)?
                .add_attrs(first)?
                .add_attrs(create_attrs(attrs))
        };
        Ok(vec![
            with_src(
                "audio",
                Tag::ALLOW_CHILDREN,
                &["autoplay", "controls", "loop", "muted", "preload"],
            )?,
            with_src(
                "video",
                Tag::ALLOW_CHILDREN,
                &[
                    "autoplay",
                    "controls",
                    "height",
                    "loop",
                    "muted",
                    "playsinline",
                    "poster",
                    "preload",
                    "width",
                ],
            )?,
            with_src(
                "img",
                Tag::PURGE_WITHOUT_ATTRS,
                &[
                    "align",
                    "alt",
                    "border",
                    "decoding",
                    "fetchpriority",
                    "height",
                    "loading",
                    "name",
                    "sizes",
                    "srcset",
                    "width",
                ],
            )?,
            with_src(
                "track",
                Tag::PURGE_WITHOUT_ATTRS,
                &["default", "kind", "label", "srclang"],
            )?,
            self.tag("picture", Tag::ALLOW_CHILDREN)?,
            self.tag("source", 0)?
                .add_attrs(create_attrs(&["media", "sizes", "src", "srcset", "type"]))?,
        ])
    }

    fn create_table_tags(&self) -> Result<Vec<Tag>, Error> {
        let common = create_attrs(&["align", "valign", "bgcolor"]);
        let table_tag = |name: &str, extra: &[&str]| -> Result<Tag, Error> {
            let mut attrs = self.global_attrs.clone();
            attrs.extend(common.clone());
            Tag::new(name, Tag::ALLOW_CHILDREN)?
                .add_attrs(attrs)?
                .add_attrs(create_attrs(extra))
        };
        let mut col_attrs = self.global_attrs.clone();
        col_attrs.extend(common.clone());
        Ok(vec![
            table_tag(
                "table",
                &["border", "cellpadding", "cellspacing", "summary"],
            )?,
            self.tag("caption", Tag::ALLOW_CHILDREN)?
                .add_attrs(create_attrs(&["align"]))?,
            table_tag("thead", &[])?,
            table_tag("tbody", &[])?,
            table_tag("tfoot", &[])?,
            table_tag("tr", &[])?,
            table_tag(
                "td",
                &[
                    "abbr", "axis", "headers", "colspan", "rowspan", "scope", "width", "height",
                ],
            )?,
            table_tag("th", &["colspan", "rowspan", "scope"])?,
            table_tag("colgroup", &["span"])?,
            Tag::new("col", 0)?
                .add_attrs(col_attrs)?
                .add_attrs(create_attrs(&["span", "width"]))?,
        ])
    }
}
