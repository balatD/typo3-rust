//! `CorrelationId`: connects the entries of `sys_history` that belong to one operation.

use typo3_php::pcre::preg_match;

use crate::Error;

const PATTERN: &[u8] = br"#^(?P<flags>[[:xdigit:]]{4})\$(?:(?P<scope>[[:alnum:]_-]+):)?(?P<subject>[[:alnum:]_-]+)(?P<aspects>(?:\/[[:alnum:]._-]+)*)$#";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CorrelationId {
    version: u32,
    capabilities: u32,
    scope: Option<String>,
    subject: Option<String>,
    aspects: Vec<String>,
}

impl Default for CorrelationId {
    fn default() -> Self {
        Self {
            version: 1,
            capabilities: 0,
            scope: None,
            subject: None,
            aspects: Vec::new(),
        }
    }
}

impl CorrelationId {
    pub fn for_scope(scope: impl Into<String>) -> Self {
        Self {
            scope: Some(scope.into()),
            ..Self::default()
        }
    }

    /// `fromString()`.
    pub fn parse(id: &str) -> Result<Self, Error> {
        let captures = preg_match(PATTERN, id.as_bytes()).ok().flatten();
        let captures = captures.ok_or_else(|| {
            Error::exception("InvalidArgumentException", 1569620858, "Unknown format")
        })?;
        let part = |name: &str| {
            let part = captures.name(name)?;
            Some(String::from_utf8_lossy(part).into_owned())
        };
        let flags = u32::from_str_radix(&part("flags").unwrap_or_default(), 16).unwrap_or(0);
        let aspects = part("aspects").unwrap_or_default();
        let aspects = aspects.trim_start_matches('/');
        Ok(Self {
            version: flags >> 10,
            capabilities: flags & 0x3ff,
            scope: part("scope"),
            subject: part("subject"),
            aspects: match aspects {
                "" => Vec::new(),
                aspects => aspects.split('/').map(str::to_string).collect(),
            },
        })
    }

    pub fn with_subject(&self, subject: &str) -> Self {
        Self {
            subject: Some(subject.to_string()),
            ..self.clone()
        }
    }

    pub fn with_aspects(&self, aspects: &[&str]) -> Self {
        Self {
            aspects: aspects.iter().map(ToString::to_string).collect(),
            ..self.clone()
        }
    }

    pub fn subject(&self) -> Option<&str> {
        self.subject.as_deref()
    }

    pub fn aspects(&self) -> &[String] {
        &self.aspects
    }
}

/// `__toString()`, which upstream refuses without a subject.
impl std::fmt::Display for CorrelationId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // `$this->version << 10 + $this->capabilities`: PHP adds first.
        let flags = match 10 + self.capabilities {
            shift @ ..64 => (u64::from(self.version) << shift) as u16,
            _ => 0,
        };
        write!(f, "{flags:04x}$")?;
        // PHP takes the scope "0" for none.
        if let Some(scope) = self.scope.as_deref().filter(|scope| *scope != "0") {
            write!(f, "{scope}:")?;
        }
        f.write_str(self.subject().unwrap_or_default())?;
        for aspect in &self.aspects {
            write!(f, "/{aspect}")?;
        }
        Ok(())
    }
}
