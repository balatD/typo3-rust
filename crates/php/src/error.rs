use std::borrow::Cow;
use std::fmt;

/// A thrown PHP exception or error, identified by its class name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub class: Cow<'static, str>,
    pub message: String,
    pub code: i64,
}

impl Error {
    pub const SYNTAX_ERROR: &'static str = "Symfony\\Component\\ExpressionLanguage\\SyntaxError";
    pub const RUNTIME_EXCEPTION: &'static str = "RuntimeException";
    pub const ERROR: &'static str = "Error";
    pub const TYPE_ERROR: &'static str = "TypeError";
    pub const VALUE_ERROR: &'static str = "ValueError";
    pub const ARGUMENT_COUNT_ERROR: &'static str = "ArgumentCountError";
    pub const ARITHMETIC_ERROR: &'static str = "ArithmeticError";
    pub const DIVISION_BY_ZERO_ERROR: &'static str = "DivisionByZeroError";

    pub fn new(class: impl Into<Cow<'static, str>>, message: impl Into<String>) -> Self {
        Self {
            class: class.into(),
            message: message.into(),
            code: 0,
        }
    }

    pub fn with_code(mut self, code: i64) -> Self {
        self.code = code;
        self
    }

    /// Whether this is Symfony's `SyntaxError`, which TYPO3 treats as a non-matching condition.
    pub fn is_syntax_error(&self) -> bool {
        self.class == Self::SYNTAX_ERROR
    }

    pub fn type_error(message: impl Into<String>) -> Self {
        Self::new(Self::TYPE_ERROR, message)
    }

    pub fn runtime(message: impl Into<String>) -> Self {
        Self::new(Self::RUNTIME_EXCEPTION, message)
    }

    /// `new SyntaxError($message, $cursor, $expression, $subject, $proposals)`.
    pub fn syntax(
        message: &[u8],
        cursor: usize,
        expression: &[u8],
        suggestion: Option<(&[u8], &[Vec<u8>])>,
    ) -> Self {
        let trimmed = message.len() - message.iter().rev().take_while(|&&c| c == b'.').count();
        let mut text = message[..trimmed].to_vec();
        text.extend_from_slice(format!(" around position {cursor}").as_bytes());
        if !expression.is_empty() && expression != b"0" {
            text.extend_from_slice(b" for expression `");
            text.extend_from_slice(expression);
            text.push(b'`');
        }
        text.push(b'.');
        if let Some((subject, proposals)) = suggestion {
            let mut best: Option<(usize, &[u8])> = None;
            for proposal in proposals {
                let distance = levenshtein(subject, proposal);
                if best.is_none_or(|(min, _)| distance < min) {
                    best = Some((distance, proposal));
                }
            }
            if let Some((distance, guess)) = best
                && distance < 3
            {
                text.extend_from_slice(b" Did you mean \"");
                text.extend_from_slice(guess);
                text.extend_from_slice(b"\"?");
            }
        }
        Self::new(Self::SYNTAX_ERROR, String::from_utf8_lossy(&text))
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.class, self.message)
    }
}

impl std::error::Error for Error {}

fn levenshtein(a: &[u8], b: &[u8]) -> usize {
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    for (i, &ca) in a.iter().enumerate() {
        let mut current = vec![i + 1; b.len() + 1];
        for (j, &cb) in b.iter().enumerate() {
            current[j + 1] = (previous[j] + usize::from(ca != cb))
                .min(previous[j + 1] + 1)
                .min(current[j] + 1);
        }
        previous = current;
    }
    previous[b.len()]
}

/// A PHP warning, notice or deprecation raised while evaluating; evaluation continues.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    pub level: Level,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Warning,
    Notice,
    Deprecated,
}

impl fmt::Display for Warning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let level = match self.level {
            Level::Warning => "Warning",
            Level::Notice => "Notice",
            Level::Deprecated => "Deprecated",
        };
        write!(f, "{level}: {}", self.message)
    }
}

/// Collects the diagnostics of one evaluation.
pub struct Warnings<'a>(pub &'a mut Vec<Warning>);

impl Warnings<'_> {
    pub fn warning(&mut self, message: impl Into<String>) {
        self.push(Level::Warning, message.into());
    }

    pub fn notice(&mut self, message: impl Into<String>) {
        self.push(Level::Notice, message.into());
    }

    pub fn deprecated(&mut self, message: impl Into<String>) {
        self.push(Level::Deprecated, message.into());
    }

    fn push(&mut self, level: Level, message: String) {
        self.0.push(Warning { level, message });
    }
}
