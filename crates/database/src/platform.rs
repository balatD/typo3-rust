//! The database systems, as the platforms of Doctrine DBAL and TYPO3 tell them apart.

/// The system a connection talks to. MariaDB and MySQL share the driver and are told apart by
/// the version the server reports, like `AbstractMySQLDriver::getDatabasePlatform()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Platform {
    Sqlite,
    MariaDb,
    MySql,
    PostgreSql,
}

impl Platform {
    /// MariaDB or MySQL.
    pub fn is_mysql_like(self) -> bool {
        matches!(self, Platform::MariaDb | Platform::MySql)
    }

    /// The key of `PlatformInformation`: `mysql` for MariaDB, too.
    pub fn identifier(self) -> &'static str {
        match self {
            Platform::Sqlite => "sqlite",
            Platform::MariaDb | Platform::MySql => "mysql",
            Platform::PostgreSql => "postgresql",
        }
    }

    /// `PlatformInformation::getMaxBindParameters()`.
    pub fn max_bind_parameters(self) -> usize {
        match self {
            Platform::Sqlite => 999,
            Platform::MariaDb | Platform::MySql => 65535,
            Platform::PostgreSql => 34464,
        }
    }

    /// `PlatformInformation::getMaxIdentifierLength()`.
    pub fn max_identifier_length(self) -> usize {
        match self {
            Platform::Sqlite => 1024,
            Platform::MariaDb | Platform::MySql | Platform::PostgreSql => 63,
        }
    }

    /// `AbstractPlatform::quoteSingleIdentifier()`: one name without dots.
    pub fn quote_single_identifier(self, name: &str) -> String {
        let quote = if self.is_mysql_like() { '`' } else { '"' };
        let mut quoted = String::with_capacity(name.len() + 2);
        quoted.push(quote);
        for character in name.chars() {
            if character == quote {
                quoted.push(quote);
            }
            quoted.push(character);
        }
        quoted.push(quote);
        quoted
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_names() {
        assert_eq!(
            Platform::Sqlite.quote_single_identifier("a\"b`c"),
            "\"a\"\"b`c\""
        );
        assert_eq!(
            Platform::PostgreSql.quote_single_identifier("a\"b"),
            "\"a\"\"b\""
        );
        assert_eq!(
            Platform::MariaDb.quote_single_identifier("a\"b`c"),
            "`a\"b``c`"
        );
        assert_eq!(Platform::MySql.quote_single_identifier("a.b"), "`a.b`");
    }
}
