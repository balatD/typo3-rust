<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Schema;

use PHPUnit\Framework\Attributes\Test;
use TYPO3\CMS\Core\Cache\Frontend\NullFrontend;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Database\Schema\DefaultTcaSchema;
use TYPO3\CMS\Core\Database\Schema\Parser\Parser;
use TYPO3\CMS\Core\Database\Schema\SchemaMigrator;
use TYPO3\CMS\Core\Schema\TcaSchemaBuilder;
use TYPO3\CMS\Core\Schema\TcaSchemaFactory;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

require_once __DIR__ . '/SchemaRecording.php';

/**
 * Records the schema of single SQL statements and TCA fields, and updates of a table with content.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/schema/oracle/MigrationOracleTest.php
 */
final class MigrationOracleTest extends FunctionalTestCase
{
    use SchemaRecording;

    private const TABLE = "CREATE TABLE a_test_table (\nuid INT(11) UNSIGNED NOT NULL AUTO_INCREMENT,\npid INT(11) UNSIGNED DEFAULT '0' NOT NULL,\ntitle VARCHAR(50) DEFAULT '' NOT NULL,\ndescription TEXT,\nPRIMARY KEY (uid),\nKEY parent (pid)\n);\n";
    private const ROWS = [
        "INSERT INTO a_test_table (uid, pid, title, description) VALUES (3, 1, 'It''s', NULL)",
        "INSERT INTO a_test_table (uid, pid, title, description) VALUES (7, 1, '', 'text')",
    ];

    private function migrator(array $tca): SchemaMigrator
    {
        $factory = new TcaSchemaFactory($this->get(TcaSchemaBuilder::class), 'oracle', new NullFrontend('oracle'));
        $factory->rebuild($tca);
        return new SchemaMigrator(
            $this->get(ConnectionPool::class),
            $this->get(Parser::class),
            new DefaultTcaSchema($factory),
            $factory,
            $this->get('cache.runtime'),
        );
    }

    /**
     * The schema of statements and TCA in an empty database.
     */
    private function create(string $sql, array $tca): array
    {
        $this->replaceSchema([]);
        try {
            $migrator = $this->migrator($tca);
            $result = $migrator->install($this->statements($sql));
        } catch (\TypeError $error) {
            throw $error;
        } catch (\Throwable $exception) {
            return ['code' => $exception->getCode(), 'message' => $exception->getMessage()];
        }
        if (!$this->isSqlite()) {
            // What the original still finds different in the database it created
            return ['statements' => self::pairs($result), 'schema' => $this->storedSchema(), 'differences' => $this->differences($migrator, $this->statements($sql))];
        }
        return ['errors' => (object)array_filter($result), 'schema' => $this->storedSchema()];
    }

    private function update(string $before, array $rows, string $after): array
    {
        $this->create($before, []);
        foreach ($rows as $row) {
            $this->connection()->executeStatement($row);
        }
        $statements = $this->statements($after);
        $migrator = $this->migrator([]);
        $differences = $this->differences($migrator, $statements);
        if (!$this->isSqlite()) {
            // What the database analyzer of the install tool offers: additions and changes, then removals
            $suggestions = [
                $migrator->getUpdateSuggestions($statements)[ConnectionPool::DEFAULT_CONNECTION_NAME],
                $migrator->getUpdateSuggestions($statements, true)[ConnectionPool::DEFAULT_CONNECTION_NAME],
            ];
            $executed = self::pairs($migrator->install($statements, true));
            $content = [];
            foreach ($this->tableNames() as [$name, $type]) {
                if ($type !== 'VIEW') {
                    $rows = $this->connection()->executeQuery('SELECT * FROM ' . $this->connection()->quoteIdentifier($name) . ' ORDER BY 1')->fetchAllAssociative();
                    $content[$name] = array_map(static fn(array $row): array => array_map(static fn(mixed $value): ?string => $value === null ? null : (string)$value, $row), $rows);
                }
            }
            return ['differences' => $differences, 'suggestions' => $suggestions, 'statements' => $executed, 'schema' => $this->storedSchema(), 'content' => $content];
        }
        $errors = array_filter($migrator->install($statements, true));
        $schema = $this->storedSchema();
        $content = [];
        foreach ($schema as [$type, $name]) {
            if ($type === 'table') {
                $content[$name] = $this->connection()->executeQuery('SELECT * FROM ' . $this->connection()->quoteIdentifier($name))->fetchAllAssociative();
            }
        }
        return ['differences' => $differences, 'errors' => (object)$errors, 'schema' => $schema, 'content' => $content];
    }

    private static function sqlCases(): array
    {
        $cases = [];
        $fixtures = dirname(__DIR__, 3) . '/typo3/sysext/core/Tests/Functional/Database/Fixtures/';
        foreach ([...glob($fixtures . '*.sql'), ...glob($fixtures . '*/*.sql')] as $file) {
            $cases[] = file_get_contents($file);
        }
        $fields = [
            'BIT(1)', 'TINYINT(4)', 'SMALLINT', 'SMALLINT UNSIGNED NOT NULL AUTO_INCREMENT PRIMARY KEY', 'MEDIUMINT UNSIGNED', 'INT', 'INTEGER(5) DEFAULT 3',
            'INT DEFAULT 1 AUTO_INCREMENT PRIMARY KEY', 'BIGINT(20) UNSIGNED DEFAULT -5 NOT NULL', 'BIGINT PRIMARY KEY', 'INT PRIMARY KEY', 'SMALLINT PRIMARY KEY',
            'REAL', 'DOUBLE PRECISION DEFAULT 1.50', "FLOAT(3,2) DEFAULT '1.5' NOT NULL", 'DOUBLE DEFAULT 1e30', 'DECIMAL', 'DECIMAL(5)', "DECIMAL(5,2) DEFAULT '0.5' NOT NULL", 'NUMERIC(10,3) DEFAULT 1.5',
            'DATE', 'DATE DEFAULT CURRENT_DATE', 'TIME(3)', 'TIME DEFAULT CURRENT_TIME', 'DATETIME DEFAULT CURRENT_TIMESTAMP', 'TIMESTAMP DEFAULT CURRENT_TIMESTAMP NOT NULL', "DATETIME DEFAULT '2024-01-01 00:00:00'", 'YEAR', 'YEAR(4)', 'YEAR DEFAULT 2024',
            'CHAR', 'CHAR(5) DEFAULT 5', "VARCHAR(10) DEFAULT 'it''s'", 'VARCHAR(0)', "VARCHAR(10) DEFAULT NULL", 'BINARY(5)', "VARBINARY(5) DEFAULT 'x'", 'TINYBLOB', 'BLOB', 'MEDIUMBLOB NOT NULL', 'LONGBLOB',
            'TINYTEXT', "TEXT DEFAULT ''", 'MEDIUMTEXT NOT NULL', 'LONGTEXT CHARACTER SET utf8 COLLATE utf8_bin', "ENUM('a','bcd','ä') DEFAULT 'a' NOT NULL", "ENUM('')", "SET('a','b')", 'JSON', "JSON DEFAULT '[]' NOT NULL", 'UUID', 'UUID NOT NULL PRIMARY KEY',
            "INT COMMENT 'A comment'", "INT DEFAULT 1 NOT NULL COMMENT 'Two\\nlines'", 'INT UNIQUE', 'INT UNIQUE KEY', 'INT KEY', 'INT KEY UNIQUE', 'VARCHAR(20) COLUMN_FORMAT FIXED STORAGE DISK',
        ];
        foreach ($fields as $field) {
            $cases[] = 'CREATE TABLE a_test_table (field ' . $field . ');';
        }
        return [
            ...$cases,
            'CREATE TABLE a_test_table ();',
            "CREATE TABLE a_test_table (field INT) COMMENT 'A table';",
            "CREATE TABLE a_test_table (field INT, other INT COMMENT 'x', KEY field (field));",
            'CREATE TABLE a_test_table (field INT, Field INT);',
            "CREATE TABLE a_test_table (field INT);\nCREATE TABLE a_test_table (Field INT);",
            "CREATE TABLE a_test_table (field INT);\nCREATE TABLE A_test_table (field INT);",
            "CREATE TABLE a_test_table (field INT, PRIMARY KEY (field));\nCREATE TABLE a_test_table (other INT, PRIMARY KEY (other));",
            "CREATE TABLE a_test_table (field INT, PRIMARY KEY (field), PRIMARY KEY (field));",
            'CREATE TABLE a_test_table (field INT PRIMARY KEY, PRIMARY KEY (field));',
            'CREATE TABLE a_test_table (PRIMARY KEY (field), field INT);',
            'CREATE TABLE a_test_table (PRIMARY KEY (field));',
            'CREATE TABLE a_test_table (field VARCHAR(20), PRIMARY KEY (field(10)));',
            'CREATE TABLE a_test_table (field INT, other INT, PRIMARY KEY (other, field));',
            'CREATE TABLE a_test_table (field INT AUTO_INCREMENT, other INT, PRIMARY KEY (field, other));',
            'CREATE TABLE a_test_table (field INT AUTO_INCREMENT);',
            'CREATE TABLE a_test_table (field INT, PRIMARY KEY foo (field));',
            'CREATE TABLE a_test_table (field INT, other INT, KEY (field), KEY (other), KEY One (field), KEY one (other), KEY two (field));',
            "CREATE TABLE a_test_table (field INT, KEY one (field));\nCREATE TABLE a_test_table (other INT, KEY one (other), KEY One (field));",
            'CREATE TABLE a_test_table (field VARCHAR(50), other INT, KEY one (field(10), other(3), field(20), FIELD));',
            'CREATE TABLE a_test_table (field INT, KEY one (Field DESC));',
            'CREATE TABLE a_test_table (field INT, KEY one (missing));',
            'CREATE TABLE a_test_table (field INT, FULLTEXT one (field), SPATIAL two (field), UNIQUE KEY three (field));',
            'CREATE TABLE a_test_table (`order` INT, `a b` INT, `select` VARCHAR(5), KEY `group` (`order`, `a b`));',
            'CREATE TABLE a_test_table (field INT, KEY `one-two` (field));',
            'CREATE TABLE a_test_table (field INT foo);',
            'CREATE TABLE a_test_table (field INT',
        ];
    }

    private static function tcaCases(): array
    {
        $table = static fn(array $columns, array $ctrl = [], array $other = []): array => ['a_test_table' => ['ctrl' => $ctrl, 'columns' => $columns] + $other];
        $cases = [];
        foreach ([
            ['type' => 'category'], ['type' => 'category', 'relationship' => 'oneToMany'], ['type' => 'category', 'relationship' => 'oneToOne'], ['type' => 'category', 'foreign_table' => 'b_test_table', 'MM' => 'a_mm'], ['type' => 'category', 'foreign_table' => 'b_test_table', 'MM' => 'a_mm', 'MM_opposite_field' => 'items', 'MM_match_fields' => ['fieldname' => 'field']],
            ['type' => 'datetime'], ['type' => 'datetime', 'nullable' => true], ['type' => 'datetime', 'dbType' => 'date'], ['type' => 'datetime', 'dbType' => 'datetime', 'nullable' => false], ['type' => 'datetime', 'dbType' => 'time', 'nullable' => true], ['type' => 'datetime', 'dbType' => 'foo'],
            ['type' => 'slug'], ['type' => 'json'], ['type' => 'uuid'], ['type' => 'file'], ['type' => 'folder'], ['type' => 'imageManipulation'], ['type' => 'flex'], ['type' => 'text'], ['type' => 'text', 'nullable' => true],
            ['type' => 'email'], ['type' => 'email', 'nullable' => true], ['type' => 'check'], ['type' => 'check', 'default' => 1], ['type' => 'check', 'default' => '2'], ['type' => 'check', 'default' => true], ['type' => 'check', 'default' => false], ['type' => 'language'],
            ['type' => 'group', 'allowed' => 'pages'], ['type' => 'group', 'allowed' => 'pages', 'MM' => 'a_mm'], ['type' => 'group', 'allowed' => 'pages, tt_content', 'MM' => 'a_mm'], ['type' => 'group', 'allowed' => '*', 'MM' => 'a_mm'], ['type' => 'group', 'allowed' => 'pages', 'MM' => 'a_mm', 'prepend_tname' => true],
            ['type' => 'group', 'allowed' => 'pages', 'MM' => 'a_mm', 'multiple' => true], ['type' => 'group', 'allowed' => '*', 'MM' => 'a_mm', 'multiple' => true], ['type' => 'group', 'MM' => 'a_mm', 'MM_oppositeUsage' => ['pages' => ['a']]], ['type' => 'group', 'relationship' => 'manyToOne'],
            ['type' => 'password'], ['type' => 'password', 'nullable' => true], ['type' => 'color'], ['type' => 'color', 'opacity' => true, 'nullable' => true],
            ['type' => 'radio'], ['type' => 'radio', 'itemsProcFunc' => 'a->b', 'items' => [['value' => 1]]], ['type' => 'radio', 'itemsProcessors' => [['a']], 'items' => [['value' => 1]]], ['type' => 'radio', 'items' => [['value' => 1], ['value' => '2']]], ['type' => 'radio', 'items' => [['value' => 1], ['value' => 'a']]],
            ['type' => 'radio', 'items' => [['value' => -32768], ['value' => 32767]]], ['type' => 'radio', 'items' => [['value' => 32768]]], ['type' => 'radio', 'items' => [['value' => '']]],
            ['type' => 'link'], ['type' => 'link', 'nullable' => true], ['type' => 'input'], ['type' => 'input', 'max' => 30], ['type' => 'input', 'max' => '255', 'nullable' => true], ['type' => 'input', 'max' => 256], ['type' => 'input', 'max' => 1000, 'nullable' => true], ['type' => 'input', 'max' => 0],
            ['type' => 'inline', 'foreign_table' => 'b_test_table'], ['type' => 'inline', 'foreign_table' => 'b_test_table', 'foreign_field' => 'parent'], ['type' => 'inline', 'foreign_table' => 'b_test_table', 'foreign_field' => 'parent', 'foreign_table_field' => 'parent_table', 'foreign_sortby' => 'sorting_parent'],
            ['type' => 'inline', 'foreign_table' => 'b_test_table', 'foreign_field' => 'known', 'foreign_table_field' => 'passed', 'foreign_sortby' => 'uid'], ['type' => 'inline', 'foreign_table' => 'c_test_table', 'foreign_field' => 'parent'], ['type' => 'inline', 'foreign_table' => 'b_test_table', 'MM' => 'a_mm'],
            ['type' => 'inline', 'foreign_table' => 'b_test_table', 'relationship' => 'manyToOne'], ['type' => 'inline', 'foreign_table' => 'b_test_table', 'relationship' => 'manyToOne', 'foreign_field' => 'parent'], ['type' => 'inline', 'foreign_table' => 'b_test_table', 'relationship' => 'oneToOne'],
            ['type' => 'number'], ['type' => 'number', 'nullable' => true], ['type' => 'number', 'range' => ['lower' => 0]], ['type' => 'number', 'range' => ['lower' => -5]], ['type' => 'number', 'format' => 'decimal'], ['type' => 'number', 'format' => 'decimal', 'nullable' => true],
            ['type' => 'country'], ['type' => 'none'], ['type' => 'passthrough'], ['type' => 'user'], ['type' => 'unknown'], [],
        ] as $config) {
            $cases[] = $table(['field' => ['config' => $config]]);
        }
        $items = static fn(mixed ...$values): array => ['items' => array_map(static fn(mixed $value): array => ['label' => 'x', 'value' => $value], $values)];
        foreach ([
            [], ['MM' => 'a_mm', 'foreign_table' => 'b_test_table'], ['MM' => 'a_mm', 'foreign_table' => 'b_test_table', 'MM_oppositeUsage' => ['b' => ['c']]], ['MM' => '', 'foreign_table' => 'b_test_table'], ['itemsProcFunc' => 'a->b'], ['itemsProcFunc' => 'a->b', 'dbFieldLength' => 10], ['itemsProcFunc' => 'a->b', 'itemsProcessors' => [['a']]],
            ['itemsProcFunc' => 'a->b', 'renderType' => 'selectSingle'] + $items(1), $items(1, 2), $items(1, 'a'), $items(1, 'a') + ['dbFieldLength' => '20', 'default' => 'a'], $items(1, 2) + ['dbFieldLength' => 20, 'default' => 2], ['foreign_table' => 'b_test_table'], ['foreign_table' => 'b_test_table', 'default' => 5],
        ] as $config) {
            $cases[] = $table(['field' => ['config' => ['type' => 'select'] + $config]]);
        }
        foreach ([
            [], $items(), $items(0, 1), $items('0', '-1'), $items(-1, 5), $items('', 1), $items('a'), $items(null, 1), $items(null, 1) + ['default' => 1], $items(null, 'a'), $items(null, 'a') + ['default' => 'a'], $items(null), $items('a') + ['dbFieldLength' => 60, 'default' => 'a'],
            $items(1, 2) + ['default' => '2'], $items(1, 2) + ['default' => 'x'], $items(1, 2) + ['foreign_table' => 'b_test_table'], ['foreign_table' => 'b_test_table'], ['foreign_table' => 'b_test_table', 'relationship' => 'manyToOne', 'default' => 3], ['fileFolderConfig' => ['folder' => 'x']] + $items(1), $items(1.0, 2), $items(1.5), $items(true),
        ] as $config) {
            $cases[] = $table(['field' => ['config' => ['type' => 'select', 'renderType' => 'selectSingle'] + $config]]);
            $cases[] = $table(['field' => ['config' => ['type' => 'select', 'maxitems' => 1] + $config]]);
        }
        $cases[] = $table(['field' => ['config' => ['type' => 'select', 'maxitems' => '1'] + $items(1, 2)]]);
        $enable = ['disabled' => 'hidden', 'starttime' => 'starttime', 'endtime' => 'endtime', 'fe_group' => 'fe_group'];
        $columns = array_fill_keys(['hidden', 'starttime', 'endtime', 'fe_group', 'sys_language_uid', 'l10n_parent', 'l10n_source', 'l10n_diffsource', 'editlock', 'description', 'title'], ['config' => ['type' => 'input']]);
        $columns['sys_language_uid'] = ['config' => ['type' => 'language']];
        $language = ['languageField' => 'sys_language_uid', 'transOrigPointerField' => 'l10n_parent'];
        $full = ['tstamp' => 'tstamp', 'crdate' => 'crdate', 'delete' => 'deleted', 'enablecolumns' => $enable, 'sortby' => 'sorting', 'descriptionColumn' => 'description', 'editlock' => 'editlock', 'origUid' => 't3_origuid', 'versioningWS' => true, 'translationSource' => 'l10n_source', 'transOrigDiffSourceField' => 'l10n_diffsource'] + $language;
        array_push(
            $cases,
            $table([]),
            ['a_test_table' => []],
            $table($columns, $full),
            $table(array_reverse($columns), $full),
            $table($columns, ['enablecolumns' => ['disabled' => 'hidden']]),
            $table([], ['enablecolumns' => ['disabled' => 'hidden']]),
            $table([], ['enablecolumns' => ['starttime' => 'starttime']]),
            $table([], ['enablecolumns' => ['endtime' => 'endtime']]),
            $table([], ['enablecolumns' => ['fe_group' => 'fe_group']]),
            $table($columns, $language),
            $table($columns, $language + ['translationSource' => 'missing', 'transOrigDiffSourceField' => 'missing']),
            $table($columns, ['languageField' => 'sys_language_uid']),
            $table($columns, ['descriptionColumn' => 'missing', 'editlock' => 'missing', 'delete' => '', 'sortby' => '', 'versioningWS' => 0]),
            $table($columns, [], ['types' => ['a' => ['showitem' => 'title', 'tstamp' => 'changed']]]),
            $table($columns, ['type' => 'title'], ['types' => ['a' => ['showitem' => 'title', 'tstamp' => 'changed']]]),
            $table(['uid' => ['config' => ['type' => 'input']], 'pid' => ['config' => ['type' => 'input']], 'Title' => ['config' => ['type' => 'input']], 'title' => ['config' => ['type' => 'text']]]),
            $table(['one' => ['config' => ['type' => 'group', 'allowed' => 'pages', 'MM' => 'a_mm']], 'two' => ['config' => ['type' => 'group', 'allowed' => '*', 'MM' => 'a_mm']]]),
            $table(['one' => ['config' => ['type' => 'group', 'allowed' => '*', 'MM' => 'a_mm']], 'two' => ['config' => ['type' => 'group', 'allowed' => 'pages', 'multiple' => true, 'MM' => 'b_mm']]]),
        );
        $result = [];
        $child = ['b_test_table' => ['ctrl' => [], 'columns' => ['known' => ['config' => ['type' => 'input']], 'passed' => ['config' => ['type' => 'passthrough']]]]];
        foreach ($cases as $tca) {
            $result[] = ['', $tca + $child];
        }
        $full = $table($columns, $full);
        return [
            ...$result,
            // Fields and indexes the SQL files define
            ["CREATE TABLE a_test_table (title TEXT, uid INT, sorting VARCHAR(5), KEY parent (title), KEY language_identifier (title));", $full],
            ["CREATE TABLE a_test_table (title TEXT, pid INT, l10n_state VARCHAR(5), KEY t3ver_oid (title), KEY translation_source (title));", $full],
            ["CREATE TABLE a_test_table (id INT, PRIMARY KEY (id));", $full],
            ["CREATE TABLE a_mm (uid_foreign INT, id INT, KEY uid_local (id));", $table(['one' => ['config' => ['type' => 'group', 'allowed' => '*', 'MM' => 'a_mm']]])],
            ["CREATE TABLE a_mm (uid INT, PRIMARY KEY (uid));", $table(['one' => ['config' => ['type' => 'group', 'allowed' => '*', 'MM' => 'a_mm']]])],
            ["CREATE TABLE a_mm (uid INT);", $table(['one' => ['config' => ['type' => 'group', 'allowed' => 'pages', 'multiple' => true, 'MM' => 'a_mm']]])],
            ["CREATE TABLE a_mm (id INT, PRIMARY KEY (id));", $table(['one' => ['config' => ['type' => 'group', 'allowed' => 'pages', 'multiple' => true, 'MM' => 'a_mm']]])],
            ["CREATE TABLE A_test_table (id INT);", $table([])],
            ["CREATE TABLE a_test_table (KEY one (title));", $full],
        ];
    }

    private static function updateCases(): array
    {
        $table = static fn(string $definition): string => str_replace('PRIMARY KEY', $definition . "\nPRIMARY KEY", self::TABLE);
        $view = "\nCREATE TABLE a_view (id INT);";
        return [
            'nothing' => [self::TABLE, self::ROWS, self::TABLE],
            'fields' => [self::TABLE, self::ROWS, $table("slug VARCHAR(20) DEFAULT 'x' NOT NULL,\nsorting INT DEFAULT 5,\nnote JSON,\n`order` DOUBLE DEFAULT 1.5,")],
            'indexes' => [self::TABLE, self::ROWS, $table("KEY title (title(10)),\nUNIQUE KEY both (title, uid),")],
            'field and index' => [self::TABLE, self::ROWS, $table("slug VARCHAR(20) DEFAULT 'x' NOT NULL,\nKEY slug (slug, title),")],
            'new table' => [self::TABLE, self::ROWS, self::TABLE . "CREATE TABLE another (uid INT AUTO_INCREMENT PRIMARY KEY, name TEXT, KEY name (name(5)));"],
            'unused table and field' => [self::TABLE . 'CREATE TABLE another (uid INT);', [...self::ROWS, 'INSERT INTO another VALUES (1)'], str_replace("title VARCHAR(50) DEFAULT '' NOT NULL,\n", '', self::TABLE)],
            'renamed field' => [self::TABLE, self::ROWS, str_replace('title ', 'headline ', self::TABLE)],
            'renamed field and a new one' => [self::TABLE, self::ROWS, str_replace("title VARCHAR(50) DEFAULT '' NOT NULL,", "headline VARCHAR(50) DEFAULT '' NOT NULL,\nslug TEXT,", self::TABLE)],
            'different case' => [self::TABLE, self::ROWS, str_replace(['title ', 'a_test_table'], ['Title ', 'A_test_table'], self::TABLE)],
            'changed field' => [self::TABLE, self::ROWS, str_replace(["title VARCHAR(50) DEFAULT ''", 'description TEXT'], ["title VARCHAR(80) DEFAULT 'x'", 'description INT'], self::TABLE)],
            'changed field in a new index' => [self::TABLE, self::ROWS, str_replace('title VARCHAR(50)', "KEY title (title),\nKEY pid_only (pid, uid),\ntitle VARCHAR(80)", self::TABLE)],
            'changed index' => [self::TABLE, self::ROWS, str_replace('KEY parent (pid)', 'KEY parent (pid, title)', self::TABLE)],
            'index became unique' => [self::TABLE, self::ROWS, str_replace('KEY parent (pid)', 'UNIQUE parent (pid)', self::TABLE)],
            'renamed index' => [self::TABLE, self::ROWS, str_replace('KEY parent (pid)', 'KEY page (pid)', self::TABLE)],
            'renamed index, ambiguous' => [self::TABLE, self::ROWS, str_replace('KEY parent (pid)', "KEY page (pid),\nKEY other (pid)", self::TABLE)],
            'unused index' => [self::TABLE, self::ROWS, str_replace(",\nKEY parent (pid)", '', self::TABLE)],
            'changed primary key' => [self::TABLE, self::ROWS, str_replace('PRIMARY KEY (uid)', 'PRIMARY KEY (uid, pid)', self::TABLE)],
            'removed primary key' => [self::TABLE, self::ROWS, str_replace(['PRIMARY KEY (uid),', ' AUTO_INCREMENT'], '', self::TABLE)],
            'view' => [self::TABLE . 'CREATE VIEW a_view AS SELECT uid FROM a_test_table;', self::ROWS, self::TABLE . $view],
            'comments' => ["CREATE TABLE a (id INT COMMENT 'One, two', name INT);", ['INSERT INTO a VALUES (1, 2)'], "CREATE TABLE a (id INT, name INT COMMENT 'Name', more INT DEFAULT 1 COMMENT 'More, or less');"],
            'prefixed unused table and field' => [str_replace('PRIMARY KEY', "zzz_deleted_old INT,\nPRIMARY KEY", self::TABLE) . 'CREATE TABLE zzz_deleted_another (uid INT);', [...self::ROWS, 'INSERT INTO zzz_deleted_another VALUES (1)'], self::TABLE],
            'table options' => [self::TABLE, self::ROWS, str_replace(');', ') ENGINE=MyISAM DEFAULT CHARACTER SET latin1 COLLATE latin1_swedish_ci;', self::TABLE)],
            'character set of a field' => [self::TABLE, self::ROWS, str_replace('title VARCHAR(50)', 'title VARCHAR(50) CHARACTER SET ascii COLLATE ascii_bin', self::TABLE)],
            'fulltext index' => [self::TABLE, self::ROWS, $table('FULLTEXT KEY words (description),')],
            'reserved word in an index' => [self::TABLE, self::ROWS, $table("`order` INT DEFAULT 0 NOT NULL,\n`select` VARCHAR(20) DEFAULT '' NOT NULL,\nKEY `order` (`order`, pid),\nKEY `select` (`select`(10)),")],
            'field of indexed_search becomes a text' => ["CREATE TABLE index_words (wid INT DEFAULT 0 NOT NULL, baseword VARCHAR(60) DEFAULT '' NOT NULL, PRIMARY KEY (wid));", ["INSERT INTO index_words VALUES (5, 'word')"], "CREATE TABLE index_words (wid VARCHAR(32) DEFAULT '' NOT NULL, baseword VARCHAR(60) DEFAULT '' NOT NULL, PRIMARY KEY (wid));"],
            // The original fails in the following cases
            'required field' => [self::TABLE, self::ROWS, $table('slug VARCHAR(20) NOT NULL,')],
            'required field and index' => [self::TABLE, self::ROWS, $table("slug VARCHAR(20) NOT NULL,\nKEY slug (slug),")],
            'required field of an empty table' => [self::TABLE, [], $table('slug VARCHAR(20) NOT NULL,')],
            'unique index of equal values' => [self::TABLE, self::ROWS, $table('UNIQUE page (pid, uid), UNIQUE only (pid, pid),')],
            'new primary key' => ["CREATE TABLE a (id INT, name INT);", ['INSERT INTO a VALUES (1, 2)', 'INSERT INTO a VALUES (1, 3)'], 'CREATE TABLE a (id INT, name INT, PRIMARY KEY (id, name));'],
            'new uid' => ["CREATE TABLE a (id INT);", ['INSERT INTO a VALUES (1)'], 'CREATE TABLE a (id INT, uid INT AUTO_INCREMENT, PRIMARY KEY (uid));'],
        ];
    }

    #[Test]
    public function record(): void
    {
        // The parser and the relation map read missing values
        set_error_handler(static fn(): bool => true, E_WARNING);
        $data = ['sql' => [], 'tca' => [], 'updates' => []];
        foreach (self::sqlCases() as $sql) {
            $data['sql'][] = ['sql' => $sql] + $this->create($sql, []);
        }
        foreach (self::tcaCases() as [$sql, $tca]) {
            $data['tca'][] = ['sql' => $sql, 'tca' => $tca] + $this->create($sql, $tca);
        }
        foreach (self::updateCases() as $name => [$before, $rows, $after]) {
            if (str_contains($before, 'CREATE VIEW')) {
                [$before, $sql] = explode('CREATE VIEW', $before);
                array_unshift($rows, 'CREATE VIEW' . $sql);
            }
            $data['updates'][] = ['name' => $name, 'before' => $before, 'rows' => $rows, 'after' => $after] + $this->update($before, $rows, $after);
        }
        restore_error_handler();
        $this->write('migrations.json', $data);
        self::assertNotEmpty($data['updates']);
    }
}
