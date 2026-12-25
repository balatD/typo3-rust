//! `Directive`, as the names in the header.

pub const DIRECTIVES: [&str; 26] = [
    "default-src",
    "base-uri",
    "child-src",
    "connect-src",
    "font-src",
    "form-action",
    "frame-ancestors",
    "frame-src",
    "img-src",
    "manifest-src",
    "media-src",
    "object-src",
    "plugin-types",
    "report-to",
    "report-uri",
    "require-trusted-types-for",
    "sandbox",
    "script-src",
    "script-src-attr",
    "script-src-elem",
    "style-src",
    "style-src-attr",
    "style-src-elem",
    "trusted-types",
    "upgrade-insecure-requests",
    "worker-src",
];

/// The directives a nonce works in.
pub const WITH_NONCE: [&str; 5] = [
    "default-src",
    "script-src",
    "script-src-elem",
    "style-src",
    "style-src-elem",
];

/// `Directive::tryFrom()`.
pub fn find(name: &str) -> Option<&'static str> {
    DIRECTIVES.into_iter().find(|directive| *directive == name)
}

/// `getAncestors()`.
pub(crate) fn ancestors(directive: &str) -> &'static [&'static str] {
    match directive {
        "child-src" | "connect-src" | "font-src" | "img-src" | "manifest-src" | "media-src"
        | "object-src" | "script-src" | "style-src" => &["default-src"],
        "frame-src" => &["child-src", "default-src"],
        "script-src-attr" | "script-src-elem" => &["script-src", "default-src"],
        "style-src-attr" | "style-src-elem" => &["style-src", "default-src"],
        "worker-src" => &["child-src", "script-src", "default-src"],
        _ => &[],
    }
}

/// `getFamily()`: the directive and those that fall back to it.
pub fn family(directive: &str) -> impl Iterator<Item = &'static str> {
    let directive = find(directive).unwrap_or_default();
    std::iter::once(directive).chain(
        DIRECTIVES
            .into_iter()
            .filter(move |child| ancestors(child).contains(&directive)),
    )
}

/// `isStandAlone()`: directives without sources.
pub(crate) fn is_stand_alone(directive: &str) -> bool {
    ["sandbox", "trusted-types", "upgrade-insecure-requests"].contains(&directive)
}

/// `isMutationReasonable()`.
pub(crate) fn is_mutation_reasonable(directive: &str) -> bool {
    [
        "connect-src",
        "font-src",
        "frame-src",
        "img-src",
        "media-src",
        "script-src-elem",
        "style-src-elem",
    ]
    .contains(&directive)
}
