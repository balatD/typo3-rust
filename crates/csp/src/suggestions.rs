//! What could be added to a policy so that it allows what a report says was blocked: the handlers
//! of `InvestigateMutationsEvent` in the core, `GoogleMapsHandler` and `AssetHandler`.

use typo3_site::uri::Uri;

use crate::directive::{self, is_mutation_reasonable};
use crate::policy::{Mutation, Policy, Suggestion};
use crate::source::{NONCE_PROXY, STRICT_DYNAMIC, Source, UriValue};
use crate::{Error, Report};

const ASSET: &str = "TYPO3\\CMS\\Core\\Security\\ContentSecurityPolicy\\Processing\\AssetHandler";
const GOOGLE_MAPS: &str =
    "TYPO3\\CMS\\Core\\Security\\ContentSecurityPolicy\\Processing\\GoogleMapsHandler";
const GOOGLE_DOMAINS: [&str; 4] = [
    "fonts.googleapis.com",
    "maps.googleapis.com",
    "fonts.gstatic.com",
    "maps.gstatic.com",
];

/// The suggestions for a report, by the policy of its scope. Those of listeners stay, unless the
/// address belongs to Google Maps.
pub fn suggestions(
    policy: &Policy,
    report: &Report,
    of_listeners: Vec<Suggestion>,
) -> Result<Vec<Suggestion>, Error> {
    let directive = directive::find(&report.detail("effective-directive")?);
    let blocked = Uri::parse(&report.detail("blocked-uri")?).ok();
    let (Some(directive), Some(blocked)) = (directive, blocked) else {
        return Ok(of_listeners);
    };
    if let Some(suggestions) = google_maps(policy, directive, &blocked)? {
        return Ok(suggestions);
    }
    if !of_listeners.is_empty() || blocked.host.is_empty() || !is_mutation_reasonable(directive) {
        return Ok(of_listeners);
    }
    assets(directive, blocked)
}

fn uri(value: &str) -> Result<Source, Error> {
    UriValue::parse(value)
        .map(Source::Uri)
        .ok_or_else(|| Error::exception(1728057216, "The URI appears to be malformed"))
}

/// `AssetHandler::createSuggestions()`.
fn assets(directive: &'static str, blocked: Uri) -> Result<Vec<Suggestion>, Error> {
    let complete = Uri {
        user_info: String::new(),
        query: String::new(),
        fragment: String::new(),
        ..blocked
    };
    let suggestion =
        |name: &str, priority: i64, label: &str, value: String| -> Result<Suggestion, Error> {
            Ok(Suggestion {
                mutations: vec![Mutation::extend(directive, vec![uri(&value)?])],
                identifier: format!("{ASSET}@{name}"),
                priority: Some(priority),
                label: Some(label.to_string()),
            })
        };
    let mut suggestions = Vec::new();
    if !complete.scheme.is_empty() {
        let host = Uri {
            path: String::new(),
            ..complete.clone()
        };
        suggestions.push(suggestion(
            "hostWithScheme",
            3,
            "Assets from host",
            host.to_string(),
        )?);
        if !complete.path.is_empty() {
            suggestions.push(suggestion(
                "completeUrl",
                2,
                "Asset from specific URL",
                complete.to_string(),
            )?);
        }
    }
    suggestions.push(suggestion(
        "wildcardHost",
        1,
        "Asset from wildcard host",
        format!("*.{}", complete.host),
    )?);
    Ok(suggestions)
}

/// `GoogleMapsHandler`: one suggestion with everything the maps need, none when the policy has
/// it, or `None` for other addresses.
fn google_maps(
    policy: &Policy,
    directive: &str,
    blocked: &Uri,
) -> Result<Option<Vec<Suggestion>>, Error> {
    let is_google = GOOGLE_DOMAINS
        .iter()
        .any(|domain| blocked.host == *domain || blocked.host.ends_with(&format!(".{domain}")));
    if !is_google {
        return Ok(None);
    }
    let uris = |values: &[&str]| {
        values
            .iter()
            .map(|value| uri(value))
            .collect::<Result<Vec<_>, _>>()
    };
    let (blob, data) = (Source::Scheme("blob"), Source::Scheme("data"));
    let https = Source::Scheme("https");
    let mut connect = uris(&[
        "*.google.com",
        "https://*.googleapis.com",
        "https://*.gstatic.com",
    ])?;
    connect.extend([blob.clone(), data]);
    let mut style = vec![NONCE_PROXY];
    style.extend(uris(&[
        "https://fonts.gstatic.com",
        "https://fonts.googleapis.com",
    ])?);
    let mutations = vec![
        Mutation::extend(
            "script-src-elem",
            vec![
                STRICT_DYNAMIC,
                https,
                Source::Keyword("unsafe-eval"),
                blob.clone(),
            ],
        ),
        Mutation::extend(
            "img-src",
            uris(&[
                "https://*.googleapis.com",
                "https://*.gstatic.com",
                "*.google.com",
                "*.googleusercontent.com",
            ])?,
        ),
        Mutation::extend("frame-src", uris(&["*.google.com"])?),
        Mutation::extend("connect-src", connect),
        Mutation::extend("font-src", uris(&["https://fonts.gstatic.com"])?),
        Mutation::extend("style-src-elem", style),
        Mutation::extend("worker-src", vec![blob]),
    ];
    let mut narrative = Policy::default();
    narrative.mutate(&mutations);
    let blocked = UriValue::parse(&blocked.to_string()).unwrap_or_default();
    if policy.contains(&narrative) {
        return Ok(Some(Vec::new()));
    }
    if !narrative.covers(directive, &blocked) {
        return Ok(None);
    }
    Ok(Some(vec![Suggestion {
        mutations,
        identifier: GOOGLE_MAPS.into(),
        priority: Some(5),
        label: Some("Google Maps".into()),
    }]))
}
