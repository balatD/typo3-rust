//! Content Security Policies, ported from `typo3/sysext/core/Classes/Security/ContentSecurityPolicy`:
//! the policy of a scope from the mutations of packages, sites and accepted resolutions, the
//! reports of browsers, and what is suggested for them.

pub mod directive;
mod hash_proxy;
mod limiter;
mod policies;
mod policy;
mod reporting;
mod source;
mod suggestions;

pub use hash_proxy::HashContents;
pub use limiter::{ReportLimiter, anonymize_ip};
pub use policies::{
    Behavior, Disposition, DispositionConfiguration, Features, PackageMutations, ReportingUrl,
    disposition_map, mutations_of_backend, mutations_of_site, scopes, site_of_scope,
};
pub use policy::{
    Compilation, Mode, Mutation, Mutations, Policy, Suggestion, is_nonce_avoidable,
    mutations_from_value, mutations_to_value,
};
pub use reporting::{
    MAX_REPORT_SIZE, Report, Reports, Resolution, Resolutions, Status, Submission, hash_equals,
    is_uuid_v4, receive, reporting_uri, uuid_v4,
};
pub use source::{NONCE_PROXY, Source, UriValue};
pub use suggestions::suggestions;

#[derive(Debug)]
pub enum Error {
    /// An exception with the code of the original, 0 for a `ValueError` or `TypeError`.
    Exception {
        code: i64,
        message: String,
    },
    Database(typo3_database::Error),
    Unsupported(String),
}

impl Error {
    pub(crate) fn exception(code: i64, message: impl Into<String>) -> Self {
        Self::Exception {
            code,
            message: message.into(),
        }
    }

    pub(crate) fn value(message: impl Into<String>) -> Self {
        Self::exception(0, message)
    }
}

impl From<typo3_database::Error> for Error {
    fn from(error: typo3_database::Error) -> Self {
        Self::Database(error)
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Exception { message, .. } => f.write_str(message),
            Self::Database(error) => f.write_str(&error.message),
            Self::Unsupported(what) => write!(f, "unsupported: {what}"),
        }
    }
}

impl std::error::Error for Error {}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(mode: &str, directive: &str, sources: &[&str]) -> Result<String, String> {
        let mutation = Mutation::parse(mode, directive, sources.iter().copied())
            .map_err(|error| error.to_string())?;
        let mut policy = Policy::default();
        policy.mutate(&[mutation]);
        let compilation = Compilation {
            nonce: "value",
            nonce_count: 1,
            use_nonce: None,
            hashes: &[],
            contents: &Files,
        };
        policy
            .compile(&compilation)
            .map_err(|error| error.to_string())
    }

    use typo3_page_renderer::csp::{HashType, HashValue};

    struct Files;

    impl HashContents for Files {
        fn glob(&self, pattern: &str) -> Result<Vec<Vec<u8>>, Error> {
            Ok(match pattern {
                "EXT:site/*.js" => vec![b"one".to_vec(), b"two".to_vec(), b"one".to_vec()],
                _ => Vec::new(),
            })
        }

        fn resource(&self, identifier: &str) -> Result<Vec<u8>, Error> {
            Ok(identifier.as_bytes().to_vec())
        }

        fn url(&self, url: &str, kind: HashType) -> Result<Option<HashValue>, Error> {
            Ok((!url.contains("missing")).then(|| HashValue::hash(b"one", kind)))
        }
    }

    /// The hashes are those of `openssl dgst -sha256 -binary | base64`.
    #[test]
    fn hashes_of_files_and_addresses() {
        const ONE: &str = "'sha256-dpLDrTVAu4A8Ags67mbNiIcSMjTqDG5xQ8Ct1z/0Me0='";
        const TWO: &str = "'sha256-P8TM/nRYcOLA2Z9x8w/wZWyN7dQcwdfT03aw2+aF4vM='";
        let source = |json: &str| {
            header(
                "set",
                "script-src",
                &["'self'", &format!("'hash-proxy-{json}'")],
            )
        };
        let files = source(r#"{"type":"sha256","glob":"EXT:site/*.js"}"#);
        assert_eq!(files.unwrap(), format!("script-src 'self' {ONE} {TWO}"));
        let resources = source(r#"{"type":"sha256","resources":["two","one"]}"#);
        assert_eq!(resources.unwrap(), format!("script-src 'self' {TWO} {ONE}"));
        let urls = r#"["https://example.org/a.js","https://example.org/missing.js"]"#;
        let urls = source(&format!(r#"{{"type":"sha256","urls":{urls}}}"#));
        assert_eq!(urls.unwrap(), format!("script-src 'self' {ONE}"));
        for invalid in [
            r#"{"type":"sha256","glob":"EXT:site/*.css"}"#,
            r#"{"glob":"EXT:site/*.js"}"#,
            r#"{"type":"md5","glob":"EXT:site/*.js"}"#,
            r#"{"type":"sha256"}"#,
            r#"{"type":"sha256","urls":["https://example.org/"]}"#,
            "text",
        ] {
            assert!(source(invalid).is_err(), "{invalid}");
        }
    }

    /// Reported addresses come from anybody and could otherwise add directives and policies.
    #[test]
    fn a_source_cannot_end_its_directive() {
        let sources = ["https://example.org/a;sandbox,default-src/x", "a;b,c"];
        assert_eq!(
            header("set", "img-src", &sources).unwrap(),
            "img-src https://example.org/a%3Bsandbox%2Cdefault-src/x a%3Bb%2Cc"
        );
        let spaces = header("set", "img-src", &["a; script-src *"]).unwrap();
        assert_eq!(spaces, "img-src a%3B%20script-src%20%2A");
        for source in ["", "https://a b;c", "'a;b'", "'a b'"] {
            let header = header("set", "img-src", &[source]);
            assert!(header.is_err(), "{source}: {header:?}");
        }
    }

    #[test]
    fn mutations_that_are_no_mutations() {
        for (mode, directive, source) in [
            ("other", "img-src", "'self'"),
            ("extend", "image-src", "'self'"),
            ("remove", "img-src", "'self'"),
            ("extend", "script-src", "'sha256-abc'"),
            ("extend", "script-src", "'hash-proxy-{\"glob\":\"*\"}'"),
        ] {
            let header = header(mode, directive, &[source]);
            assert!(header.is_err(), "{mode} {directive} {source}: {header:?}");
        }
    }
}
