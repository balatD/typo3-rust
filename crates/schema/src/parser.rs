//! `Parser\Parser`: the syntax tree of a `CREATE TABLE` statement in the MySQL dialect of
//! `ext_tables.sql`.

use indexmap::IndexMap;
use typo3_datahandler::php;
use typo3_php::Value;

use crate::Error;
use crate::lexer::{Token, tokens};

pub type Options = IndexMap<&'static str, Value>;

/// `AST\CreateTableStatement`.
#[derive(Debug, Clone)]
pub struct CreateTable {
    pub name: String,
    pub temporary: bool,
    pub items: Vec<Item>,
    pub options: Options,
}

#[derive(Debug, Clone)]
pub enum Item {
    Column(Box<ColumnDefinition>),
    Index(IndexDefinition),
    ForeignKey(ForeignKeyDefinition),
}

/// `AST\CreateColumnDefinitionItem`.
#[derive(Debug, Clone)]
pub struct ColumnDefinition {
    pub name: String,
    pub data_type: DataType,
    pub allow_null: bool,
    pub default: Option<Value>,
    pub auto_increment: bool,
    pub index: bool,
    pub unique: bool,
    pub primary: bool,
    pub comment: Option<String>,
    pub column_format: Option<&'static str>,
    pub storage: Option<&'static str>,
    pub reference: Option<Reference>,
}

/// `AST\DataType\AbstractDataType`.
#[derive(Debug, Clone)]
pub struct DataType {
    /// The class name without `DataType`.
    pub name: &'static str,
    pub length: i64,
    pub precision: i64,
    pub scale: i64,
    pub fixed: bool,
    pub unsigned: bool,
    pub options: Options,
    pub values: Vec<String>,
}

/// `AST\CreateIndexDefinitionItem`.
#[derive(Debug, Clone)]
pub struct IndexDefinition {
    pub name: String,
    pub primary: bool,
    pub unique: bool,
    pub spatial: bool,
    pub fulltext: bool,
    pub index_type: &'static str,
    pub columns: Vec<IndexColumn>,
    pub options: Options,
}

/// `AST\IndexColumnName`.
#[derive(Debug, Clone)]
pub struct IndexColumn {
    pub name: String,
    pub length: i64,
    pub direction: Option<&'static str>,
}

/// `AST\CreateForeignKeyDefinitionItem`.
#[derive(Debug, Clone)]
pub struct ForeignKeyDefinition {
    pub name: String,
    pub columns: Vec<IndexColumn>,
    pub reference: Reference,
}

/// `AST\ReferenceDefinition`.
#[derive(Debug, Clone)]
pub struct Reference {
    pub table: String,
    pub columns: Vec<IndexColumn>,
    pub match_type: Option<String>,
    pub on_delete: Option<&'static str>,
    pub on_update: Option<&'static str>,
}

/// `Parser::getAST()`.
pub fn parse(statement: &str) -> Result<CreateTable, Error> {
    let mut parser = Parser {
        statement,
        tokens: tokens(statement)?,
        next: 0,
    };
    let table = parser.create_statement()?;
    if parser.lookahead().is_some() {
        return Err(parser.syntax_error("end of string"));
    }
    Ok(table)
}

struct Parser<'a> {
    statement: &'a str,
    tokens: Vec<Token>,
    next: usize,
}

impl Parser<'_> {
    fn lookahead(&self) -> Option<&Token> {
        self.tokens.get(self.next)
    }

    /// The kind of the next token, empty at the end.
    fn kind(&self) -> &'static str {
        self.lookahead().map_or("", |token| token.kind)
    }

    fn is_next(&self, kinds: &[&str]) -> bool {
        kinds.contains(&self.kind())
    }

    /// The next token's value, empty at the end.
    fn take(&mut self) -> String {
        let value = self.lookahead().map(|token| token.value.clone());
        self.next += 1;
        value.unwrap_or_default()
    }

    fn expect(&mut self, kind: &str) -> Result<String, Error> {
        if self.kind() != kind {
            let constant = format!("TYPO3\\CMS\\Core\\Database\\Schema\\Parser\\Lexer::T_{kind}");
            return Err(self.syntax_error(&constant));
        }
        Ok(self.take())
    }

    /// Takes the next token if it is of this kind.
    fn accept(&mut self, kind: &str) -> bool {
        let accepted = self.kind() == kind;
        if accepted {
            self.next += 1;
        }
        accepted
    }

    fn syntax_error(&self, expected: &str) -> Error {
        self.syntax_error_at(expected, self.lookahead())
    }

    fn syntax_error_at(&self, expected: &str, token: Option<&Token>) -> Error {
        let position = token.map(|token| token.position.to_string());
        let got = match (self.lookahead(), token) {
            (Some(_), Some(token)) => format!("'{}'", token.value),
            _ => "end of string.".to_string(),
        };
        Error::new(
            1471504821,
            format!(
                "[SQL Error] line 0, col {}: Error: Expected {expected}, got {got}",
                position.unwrap_or_default()
            ),
        )
    }

    fn semantic_error(&self, message: &str) -> Error {
        const DISTANCE: usize = 12;
        let Some(token) = self.lookahead() else {
            // A TypeError of the original
            return Error::new(
                0,
                "substr(): Argument #2 ($offset) must be of type int, null given",
            );
        };
        let position = token.position;
        let statement = self.statement.as_bytes();
        let from = (position + DISTANCE).min(statement.len());
        let length = statement[from..]
            .iter()
            .position(|byte| *byte == b' ')
            .map_or(DISTANCE, |space| from + space - position);
        let near = &statement[position..(position + length).min(statement.len())];
        Error::new(
            1471504822,
            format!(
                "[Semantic Error] line 0, col {position} near '{}': Error: {message}",
                String::from_utf8_lossy(near)
            ),
        )
    }

    fn create_statement(&mut self) -> Result<CreateTable, Error> {
        if self.kind() != "CREATE" {
            return Err(self.syntax_error("CREATE"));
        }
        self.next += 1;
        if !self.is_next(&["TEMPORARY", "TABLE"]) {
            return Err(self.syntax_error("TEMPORARY or TABLE"));
        }
        let temporary = self.accept("TEMPORARY");
        self.expect("TABLE")?;
        if self.accept("IF") {
            self.expect("NOT")?;
            self.expect("EXISTS")?;
        }
        let name = self.take();
        let items = self.create_definition()?;
        let options = self.table_options()?;
        self.expect("SEMICOLON")?;
        Ok(CreateTable {
            name,
            temporary,
            items,
            options,
        })
    }

    fn create_definition(&mut self) -> Result<Vec<Item>, Error> {
        self.expect("OPEN_PARENTHESIS")?;
        let mut items = Vec::new();
        if self.accept("CLOSE_PARENTHESIS") {
            return Ok(items);
        }
        items.push(self.create_definition_item()?);
        while self.accept("COMMA") {
            if self.is_next(&["CLOSE_PARENTHESIS"]) {
                break;
            }
            items.push(self.create_definition_item()?);
        }
        self.expect("CLOSE_PARENTHESIS")?;
        Ok(items)
    }

    fn create_definition_item(&mut self) -> Result<Item, Error> {
        match self.kind() {
            "FULLTEXT" | "SPATIAL" | "PRIMARY" | "UNIQUE" | "KEY" | "INDEX" => {
                self.index_definition().map(Item::Index)
            }
            "FOREIGN" => self.foreign_key_definition().map(Item::ForeignKey),
            "CONSTRAINT" => {
                Err(self.semantic_error("CONSTRAINT [symbol] index definition part not supported"))
            }
            "CHECK" => Err(self.semantic_error("CHECK (expr) create definition not supported")),
            _ => self
                .column_definition()
                .map(|column| Item::Column(Box::new(column))),
        }
    }

    fn index_definition(&mut self) -> Result<IndexDefinition, Error> {
        let kind = self.kind();
        self.next += 1;
        match kind {
            "PRIMARY" => {
                self.expect("KEY")?;
            }
            "UNIQUE" | "FULLTEXT" | "SPATIAL" if self.is_next(&["INDEX", "KEY"]) => self.next += 1,
            _ => {}
        }
        let name = self.index_name();
        let (fulltext, spatial) = (kind == "FULLTEXT", kind == "SPATIAL");
        let index_type = if fulltext || spatial {
            ""
        } else {
            self.index_type()?
        };
        Ok(IndexDefinition {
            name,
            primary: kind == "PRIMARY",
            unique: kind == "UNIQUE",
            spatial,
            fulltext,
            index_type,
            columns: self.index_columns()?,
            options: self.index_options()?,
        })
    }

    fn foreign_key_definition(&mut self) -> Result<ForeignKeyDefinition, Error> {
        self.expect("FOREIGN")?;
        self.expect("KEY")?;
        Ok(ForeignKeyDefinition {
            name: self.index_name(),
            columns: self.index_columns()?,
            reference: self.reference_definition()?,
        })
    }

    fn index_name(&mut self) -> String {
        if self.is_next(&["USING", "OPEN_PARENTHESIS"]) {
            return String::new();
        }
        self.take()
    }

    fn index_type(&mut self) -> Result<&'static str, Error> {
        if !self.accept("USING") {
            return Ok("");
        }
        if self.accept("BTREE") {
            Ok("BTREE")
        } else if self.accept("HASH") {
            Ok("HASH")
        } else {
            Err(self.syntax_error("BTREE or HASH"))
        }
    }

    fn index_options(&mut self) -> Result<Options, Error> {
        let mut options = Options::new();
        while !self.is_next(&["", "COMMA", "CLOSE_PARENTHESIS"]) {
            match self.kind() {
                "KEY_BLOCK_SIZE" => {
                    self.next += 1;
                    let size = php::int(&self.option_value());
                    options.insert("key_block_size", size.into());
                }
                "USING" => {
                    options.insert("index_type", self.index_type()?.into());
                }
                "WITH" => {
                    self.next += 1;
                    self.expect("PARSER")?;
                    options.insert("parser", self.take().into());
                }
                "COMMENT" => {
                    self.next += 1;
                    options.insert("comment", self.expect("STRING")?.into());
                }
                _ => {
                    return Err(self.syntax_error("KEY_BLOCK_SIZE, USING, WITH PARSER or COMMENT"));
                }
            }
        }
        Ok(options)
    }

    fn column_definition(&mut self) -> Result<ColumnDefinition, Error> {
        let name = self.take();
        let mut column = ColumnDefinition {
            name,
            data_type: self.data_type()?,
            allow_null: true,
            default: None,
            auto_increment: false,
            index: false,
            unique: false,
            primary: false,
            comment: None,
            column_format: None,
            storage: None,
            reference: None,
        };
        while !self.is_next(&["", "COMMA", "CLOSE_PARENTHESIS"]) {
            match self.kind() {
                "NOT" => {
                    self.next += 1;
                    self.expect("NULL")?;
                    column.allow_null = false;
                }
                "NULL" => {
                    self.next += 1;
                    column.allow_null = true;
                }
                "DEFAULT" => {
                    self.next += 1;
                    column.default = Some(self.default_value()?);
                }
                "AUTO_INCREMENT" => {
                    self.next += 1;
                    column.auto_increment = true;
                }
                "UNIQUE" => {
                    self.next += 1;
                    self.accept("KEY");
                    column.unique = true;
                }
                "PRIMARY" => {
                    self.next += 1;
                    self.accept("KEY");
                    column.primary = true;
                }
                "KEY" => {
                    self.next += 1;
                    column.index = true;
                }
                "COMMENT" => {
                    self.next += 1;
                    if self.is_next(&["STRING"]) {
                        column.comment = Some(self.take());
                    }
                }
                "COLUMN_FORMAT" => {
                    self.next += 1;
                    if self.accept("FIXED") {
                        column.column_format = Some("fixed");
                    } else if self.accept("DYNAMIC") {
                        column.column_format = Some("dynamic");
                    } else {
                        self.expect("DEFAULT")?;
                    }
                }
                "STORAGE" => {
                    self.next += 1;
                    if self.accept("MEMORY") {
                        column.storage = Some("memory");
                    } else if self.accept("DISK") {
                        column.storage = Some("disk");
                    } else {
                        self.expect("DEFAULT")?;
                    }
                }
                "REFERENCES" => column.reference = Some(self.reference_definition()?),
                kind @ ("CHARACTER" | "COLLATE") => {
                    let types = [
                        "Char",
                        "VarChar",
                        "Text",
                        "TinyText",
                        "MediumText",
                        "LongText",
                    ];
                    if !types.contains(&column.data_type.name) {
                        let what = if kind == "COLLATE" {
                            kind
                        } else {
                            "CHARACTER SET"
                        };
                        return Err(self.syntax_error(&format!(
                            "{what} only supported for CHAR, VARCHAR, TEXT, MEDIUMTEXT, LONGTEXT, ENUM or SET columns"
                        )));
                    }
                    self.character_option(&mut column.data_type.options)?;
                }
                _ => {
                    return Err(self.syntax_error(
                        "NOT, NULL, DEFAULT, AUTO_INCREMENT, UNIQUE, PRIMARY, COMMENT, COLUMN_FORMAT, STORAGE, REFERENCES, CHARACTER SET or COLLATE",
                    ));
                }
            }
        }
        Ok(column)
    }

    fn data_type(&mut self) -> Result<DataType, Error> {
        let name = match self.kind() {
            "BIT" => "Bit",
            "TINYINT" => "TinyInt",
            "SMALLINT" => "SmallInt",
            "MEDIUMINT" => "MediumInt",
            "INT" | "INTEGER" => "Integer",
            "BIGINT" => "BigInt",
            "REAL" => "Real",
            "DOUBLE" => "Double",
            "FLOAT" => "Float",
            "DECIMAL" => "Decimal",
            "NUMERIC" => "Numeric",
            "DATE" => "Date",
            "TIME" => "Time",
            "TIMESTAMP" => "Timestamp",
            "DATETIME" => "DateTime",
            "YEAR" => "Year",
            "CHAR" => "Char",
            "VARCHAR" => "VarChar",
            "BINARY" => "Binary",
            "VARBINARY" => "VarBinary",
            "TINYBLOB" => "TinyBlob",
            "BLOB" => "Blob",
            "MEDIUMBLOB" => "MediumBlob",
            "LONGBLOB" => "LongBlob",
            "TINYTEXT" => "TinyText",
            "TEXT" => "Text",
            "MEDIUMTEXT" => "MediumText",
            "LONGTEXT" => "LongText",
            "ENUM" => "Enum",
            "SET" => "Set",
            "JSON" => "Json",
            "UUID" => "Uuid",
            _ => {
                return Err(self.syntax_error(
                    "BIT, TINYINT, SMALLINT, MEDIUMINT, INT, INTEGER, BIGINT, REAL, DOUBLE, FLOAT, DECIMAL, NUMERIC, DATE, TIME, TIMESTAMP, DATETIME, YEAR, CHAR, VARCHAR, BINARY, VARBINARY, TINYBLOB, BLOB, MEDIUMBLOB, LONGBLOB, TINYTEXT, TEXT, MEDIUMTEXT, LONGTEXT, ENUM, SET, or JSON",
                ));
            }
        };
        self.next += 1;
        let mut data_type = DataType {
            name,
            length: 0,
            precision: -1,
            scale: -1,
            fixed: matches!(name, "Char" | "Binary"),
            unsigned: false,
            options: Options::new(),
            values: Vec::new(),
        };
        match name {
            "TinyInt" | "SmallInt" | "MediumInt" | "Integer" | "BigInt" => {
                data_type.length = self.length()?;
                data_type.options = self.numeric_options();
                data_type.unsigned = data_type.options["unsigned"].to_bool();
            }
            "Real" | "Double" | "Float" | "Decimal" | "Numeric" => {
                if name == "Double" {
                    self.accept("PRECISION");
                }
                self.decimals(&mut data_type)?;
                data_type.options = self.numeric_options();
            }
            "Time" | "Timestamp" | "DateTime" => data_type.length = self.fractional_seconds()?,
            "Bit" | "Binary" => data_type.length = self.length()?,
            "VarBinary" => data_type.length = self.required_length()?,
            "Char" => {
                data_type.length = self.length()?;
                data_type.options = self.character_options(true)?;
            }
            "VarChar" => {
                data_type.length = self.required_length()?;
                data_type.options = self.character_options(true)?;
            }
            "TinyBlob" => data_type.length = 255,
            "Blob" => data_type.length = 65535,
            "MediumBlob" => data_type.length = 16777215,
            "LongBlob" | "Json" => data_type.length = 2147483647,
            "TinyText" | "Text" | "MediumText" | "LongText" => {
                data_type.length = match name {
                    "TinyText" => 255,
                    "Text" => 65535,
                    "MediumText" => 16777215,
                    _ => 2147483647,
                };
                data_type.options = self.character_options(true)?;
            }
            "Enum" | "Set" => {
                data_type.values = self.value_list()?;
                data_type.options = self.character_options(false)?;
            }
            _ => {}
        }
        Ok(data_type)
    }

    fn default_value(&mut self) -> Result<Value, Error> {
        let kind = self.kind();
        if !["INTEGER", "FLOAT", "STRING", "CURRENT_TIMESTAMP", "NULL"].contains(&kind) {
            return Err(self.syntax_error("String, Integer, Float, NULL or CURRENT_TIMESTAMP"));
        }
        let value = Value::from(self.take());
        Ok(match kind {
            "INTEGER" => Value::Int(php::int(&value)),
            "FLOAT" => Value::Float(php::float(&value)),
            "CURRENT_TIMESTAMP" => Value::from("CURRENT_TIMESTAMP"),
            "NULL" => Value::Null,
            _ => value,
        })
    }

    /// `(int)` of a token that has to be an integer.
    fn integer(&mut self) -> Result<i64, Error> {
        Ok(php::int(&Value::from(self.expect("INTEGER")?)))
    }

    fn length(&mut self) -> Result<i64, Error> {
        if !self.accept("OPEN_PARENTHESIS") {
            return Ok(0);
        }
        let length = self.integer()?;
        self.expect("CLOSE_PARENTHESIS")?;
        Ok(length)
    }

    fn required_length(&mut self) -> Result<i64, Error> {
        if !self.is_next(&["OPEN_PARENTHESIS"]) {
            return Err(
                self.semantic_error("The current data type requires a field length definition.")
            );
        }
        self.length()
    }

    fn decimals(&mut self, data_type: &mut DataType) -> Result<(), Error> {
        if !self.accept("OPEN_PARENTHESIS") {
            return Ok(());
        }
        data_type.precision = self.integer()?;
        if self.accept("COMMA") {
            data_type.scale = self.integer()?;
        }
        self.expect("CLOSE_PARENTHESIS")?;
        Ok(())
    }

    fn numeric_options(&mut self) -> Options {
        let mut options = Options::from([("unsigned", false.into()), ("zerofill", false.into())]);
        loop {
            let option = if self.accept("UNSIGNED") {
                "unsigned"
            } else if self.accept("ZEROFILL") {
                "zerofill"
            } else {
                return options;
            };
            options.insert(option, true.into());
        }
    }

    fn fractional_seconds(&mut self) -> Result<i64, Error> {
        let length = self.length()?;
        let limit = match length {
            ..0 => ">= 0",
            0..=6 => return Ok(length),
            _ => "<= 6",
        };
        Err(self.semantic_error(&format!(
            "the fractional seconds part for TIME, DATETIME or TIMESTAMP columns must {limit}"
        )))
    }

    fn character_options(&mut self, binary: bool) -> Result<Options, Error> {
        let mut options = Options::new();
        if binary {
            options.insert("binary", false.into());
        }
        options.insert("charset", Value::Null);
        options.insert("collation", Value::Null);
        loop {
            if binary && self.accept("BINARY") {
                options.insert("binary", true.into());
            } else if self.is_next(&["CHARACTER", "COLLATE"]) {
                self.character_option(&mut options)?;
            } else {
                return Ok(options);
            }
        }
    }

    /// `CHARACTER SET name` or `COLLATE name`.
    fn character_option(&mut self, options: &mut Options) -> Result<(), Error> {
        let option = if self.accept("CHARACTER") {
            self.expect("SET")?;
            "charset"
        } else {
            self.expect("COLLATE")?;
            "collation"
        };
        options.insert(option, self.expect("STRING")?.into());
        Ok(())
    }

    fn value_list(&mut self) -> Result<Vec<String>, Error> {
        self.expect("OPEN_PARENTHESIS")?;
        let mut values = vec![self.expect("STRING")?];
        while self.accept("COMMA") {
            values.push(self.expect("STRING")?);
        }
        self.expect("CLOSE_PARENTHESIS")?;
        Ok(values)
    }

    fn reference_definition(&mut self) -> Result<Reference, Error> {
        self.expect("REFERENCES")?;
        let mut reference = Reference {
            table: self.take(),
            columns: self.index_columns()?,
            match_type: None,
            on_delete: None,
            on_update: None,
        };
        while !self.is_next(&["COMMA", "CLOSE_PARENTHESIS"]) {
            if self.accept("MATCH") {
                reference.match_type = Some(self.take());
            } else if self.accept("ON") {
                if self.accept("DELETE") {
                    reference.on_delete = Some(self.reference_option()?);
                } else {
                    self.expect("UPDATE")?;
                    reference.on_update = Some(self.reference_option()?);
                }
            } else {
                return Err(self.syntax_error("MATCH, ON DELETE or ON UPDATE"));
            }
        }
        Ok(reference)
    }

    fn index_columns(&mut self) -> Result<Vec<IndexColumn>, Error> {
        self.expect("OPEN_PARENTHESIS")?;
        let mut columns = vec![self.index_column()?];
        while self.accept("COMMA") {
            columns.push(self.index_column()?);
        }
        self.expect("CLOSE_PARENTHESIS")?;
        Ok(columns)
    }

    fn index_column(&mut self) -> Result<IndexColumn, Error> {
        Ok(IndexColumn {
            name: self.take(),
            length: self.length()?,
            direction: if self.accept("ASC") {
                Some("ASC")
            } else if self.accept("DESC") {
                Some("DESC")
            } else {
                None
            },
        })
    }

    fn reference_option(&mut self) -> Result<&'static str, Error> {
        if self.accept("RESTRICT") {
            Ok("RESTRICT")
        } else if self.accept("CASCADE") {
            Ok("CASCADE")
        } else if self.accept("SET") {
            self.expect("NULL")?;
            Ok("SET NULL")
        } else if self.accept("NO") {
            self.expect("ACTION")?;
            Ok("NO ACTION")
        } else {
            Err(self.syntax_error("RESTRICT, CASCADE, SET NULL or NO ACTION"))
        }
    }

    fn table_options(&mut self) -> Result<Options, Error> {
        let mut options = Options::new();
        while !self.is_next(&["", "SEMICOLON"]) {
            let (option, numeric, valid): (_, _, &[&str]) = match self.kind() {
                "DEFAULT" => {
                    self.next += 1;
                    continue;
                }
                "ENGINE" => ("engine", false, &[]),
                "AUTO_INCREMENT" => ("auto_increment", true, &[]),
                "AVG_ROW_LENGTH" => ("average_row_length", true, &[]),
                "CHARACTER" => ("character_set", false, &[]),
                "CHECKSUM" => ("checksum", true, &[]),
                "COLLATE" => ("collation", false, &[]),
                "COMMENT" => ("comment", false, &[]),
                "COMPRESSION" => ("compression", false, &["ZLIB", "LZ4", "NONE"]),
                "CONNECTION" => ("connection", false, &[]),
                "DATA" => ("data_directory", false, &[]),
                "DELAY_KEY_WRITE" => ("delay_key_write", true, &[]),
                "ENCRYPTION" => ("encryption", false, &["Y", "N"]),
                "INDEX" => ("index_directory", false, &[]),
                "INSERT_METHOD" => ("insert_method", false, &["NO", "FIRST", "LAST"]),
                "KEY_BLOCK_SIZE" => ("key_block_size", true, &[]),
                "MAX_ROWS" => ("max_rows", true, &[]),
                "MIN_ROWS" => ("min_rows", true, &[]),
                "PACK_KEYS" => ("pack_keys", false, &["0", "1", "DEFAULT"]),
                "PASSWORD" => ("password", false, &[]),
                "ROW_FORMAT" => (
                    "row_format",
                    false,
                    &[
                        "DEFAULT",
                        "DYNAMIC",
                        "FIXED",
                        "COMPRESSED",
                        "REDUNDANT",
                        "COMPACT",
                    ],
                ),
                "STATS_AUTO_RECALC" => ("stats_auto_recalc", false, &["0", "1", "DEFAULT"]),
                "STATS_PERSISTENT" => ("stats_persistent", false, &["0", "1", "DEFAULT"]),
                "STATS_SAMPLE_PAGES" => ("stats_sample_pages", false, &["0", "1", "DEFAULT"]),
                "TABLESPACE" => ("tablespace", false, &[]),
                _ => {
                    return Err(self.syntax_error(
                        "DEFAULT, ENGINE, AUTO_INCREMENT, AVG_ROW_LENGTH, CHARACTER SET, CHECKSUM, COLLATE, COMMENT, COMPRESSION, CONNECTION, DATA DIRECTORY, DELAY_KEY_WRITE, ENCRYPTION, INDEX DIRECTORY, INSERT_METHOD, KEY_BLOCK_SIZE, MAX_ROWS, MIN_ROWS, PACK_KEYS, PASSWORD, ROW_FORMAT, STATS_AUTO_RECALC, STATS_PERSISTENT, STATS_SAMPLE_PAGES or TABLESPACE",
                    ));
                }
            };
            self.next += 1;
            match option {
                "character_set" => {
                    self.expect("SET")?;
                }
                "data_directory" | "index_directory" => {
                    self.expect("DIRECTORY")?;
                }
                _ => {}
            }
            let mut value = self.option_value();
            if numeric {
                value = Value::Int(php::int(&value));
            } else if !valid.is_empty() {
                // Only the row format is case sensitive
                let mut text = php::string(&value);
                if option != "row_format" {
                    text.make_ascii_uppercase();
                }
                if !valid.contains(&text.as_str()) {
                    let expected = match valid.split_last() {
                        Some((last, rest)) if option != "row_format" => {
                            format!("{} or {last}", rest.join(", "))
                        }
                        _ => valid.join(", "),
                    };
                    let token = self.next.checked_sub(1).and_then(|i| self.tokens.get(i));
                    return Err(self.syntax_error_at(&expected, token));
                }
                value = text.into();
            }
            options.insert(option, value);
        }
        Ok(options)
    }

    /// The value of an option after an optional "=".
    fn option_value(&mut self) -> Value {
        self.accept("EQUALS");
        self.take().into()
    }
}
