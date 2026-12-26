//! The files and addresses behind the sources `'hash-proxy-…'` of Content Security Policies.

use std::cell::RefCell;
use std::collections::HashMap;

use typo3_core::path::{ResolveError, get_file_abs_file_name, resolve_package_path};
use typo3_csp::{Error, HashContents};
use typo3_page_renderer::csp::{HashType, HashValue};

use crate::Instance;

/// `HashProxy::CACHE_LIFETIME`: a week.
const LIFETIME: i64 = 604_800;

/// The hashes of answers, also of requests that failed, and until when they are used.
pub(crate) type UrlHashes = RefCell<HashMap<(String, &'static str), (i64, Option<HashValue>)>>;

impl HashContents for Instance {
    fn glob(&self, pattern: &str) -> Result<Vec<Vec<u8>>, Error> {
        let path = get_file_abs_file_name(&self.environment, &self.packages, pattern);
        Ok(glob(&self.environment.real_path(&path).to_string_lossy())
            .iter()
            .filter(|path| std::path::Path::new(path).is_file())
            .filter_map(|path| std::fs::read(path).ok())
            .collect())
    }

    fn resource(&self, identifier: &str) -> Result<Vec<u8>, Error> {
        let path = match resolve_package_path(&self.packages, identifier) {
            Ok(path) => path,
            Err(ResolveError::NotAPackagePath) => {
                let what = format!("the resource {identifier} in 'hash-proxy-…'");
                return Err(Error::Unsupported(what));
            }
            Err(ResolveError::Invalid) => String::new(),
        };
        std::fs::read(self.environment.real_path(&path)).map_err(|_| Error::Exception {
            code: 0,
            message: format!("The resource \"{identifier}\" does not exist"),
        })
    }

    fn url(&self, url: &str, kind: HashType) -> Result<Option<HashValue>, Error> {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        let now = now.map_or(0, |now| now.as_secs() as i64);
        let key = (url.to_string(), kind.value());
        if let Some((until, hash)) = self.url_hashes.borrow().get(&key)
            && *until > now
        {
            return Ok(hash.clone());
        }
        let settings = self.fal_settings();
        let client = settings.and_then(|settings| settings.http_client.clone());
        let Some(client) = client else {
            return Err(Error::Unsupported("addresses in 'hash-proxy-…'".into()));
        };
        let body = client.get(url).ok().flatten();
        let hash = body.map(|body| HashValue::hash(&body, kind));
        let entry = (now + LIFETIME, hash.clone());
        self.url_hashes.borrow_mut().insert(key, entry);
        Ok(hash)
    }
}

/// `glob()` of PHP: the paths a pattern matches, sorted.
fn glob(pattern: &str) -> Vec<String> {
    let Some(pattern) = pattern.strip_prefix('/') else {
        return Vec::new();
    };
    let mut paths = vec![String::new()];
    for segment in pattern.split('/') {
        if !segment.contains(['*', '?', '[']) {
            for path in &mut paths {
                path.push('/');
                path.push_str(segment);
            }
            continue;
        }
        let mut found = Vec::new();
        for path in paths {
            let entries = std::fs::read_dir(format!("{path}/"));
            for entry in entries.into_iter().flatten().flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let is_hidden = name.starts_with('.') && !segment.starts_with('.');
                if !is_hidden && matches(segment.as_bytes(), name.as_bytes()) {
                    found.push(format!("{path}/{name}"));
                }
            }
        }
        paths = found;
    }
    paths.retain(|path| std::path::Path::new(path).exists());
    paths.sort();
    paths
}

/// `fnmatch()` for a name.
fn matches(pattern: &[u8], name: &[u8]) -> bool {
    match (pattern, name) {
        ([], []) => true,
        ([b'*', rest @ ..], _) => (0..=name.len()).any(|start| matches(rest, &name[start..])),
        ([b'?', rest @ ..], [_, name @ ..]) => matches(rest, name),
        ([b'[', set @ ..], [byte, name @ ..]) => {
            let is_negated = matches!(set, [b'!' | b'^', ..]);
            let set = &set[usize::from(is_negated)..];
            // "]" as the first character belongs to the set
            let Some(end) = set.iter().skip(1).position(|byte| *byte == b']') else {
                return *byte == b'[' && matches(&pattern[1..], name);
            };
            let (mut set, rest) = (&set[..=end], &set[end + 2..]);
            let mut is_in = false;
            while let [first, tail @ ..] = set {
                if let [b'-', last, tail @ ..] = tail {
                    is_in |= (first..=last).contains(&byte);
                    set = tail;
                } else {
                    is_in |= first == byte;
                    set = tail;
                }
            }
            is_in != is_negated && matches(rest, name)
        }
        ([first, rest @ ..], [byte, name @ ..]) => first == byte && matches(rest, name),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns() {
        for (pattern, name, expected) in [
            ("*.js", "main.js", true),
            ("*.js", "main.js.map", false),
            ("m?in.*", "main.js", true),
            ("main-[0-9a-f]*.js", "main-7e.js", true),
            ("main-[0-9a-f]*.js", "main-x7e.js", false),
            ("[!a]*", "main.js", true),
            ("[!m]*", "main.js", false),
            ("[]a]", "]", true),
            ("[a", "[a", true),
            ("", "", true),
        ] {
            let actual = matches(pattern.as_bytes(), name.as_bytes());
            assert_eq!(actual, expected, "{pattern} {name}");
        }
    }
}
