<?php

/**
 * Records the syntax tree or the error of CREATE TABLE statements: the fragments of the upstream
 * parser tests, all SQL files of the repository and own cases. Also the statements `SqlReader`
 * finds in SQL files.
 *
 * Usage: Build/Scripts/rustOracle.sh schema
 */

declare(strict_types=1);

use TYPO3\CMS\Core\Database\Schema\Parser\AST\DataType\AbstractDataType;
use TYPO3\CMS\Core\Database\Schema\Parser\Lexer;
use TYPO3\CMS\Core\Database\Schema\Parser\Parser;
use TYPO3\CMS\Core\Database\Schema\SqlReader;

require 'vendor/autoload.php';

const LF = "\n";

// The parser reads properties of the missing token at the end of a statement
error_reporting(E_ALL & ~E_WARNING & ~E_DEPRECATED);

function dump(mixed $value): mixed
{
    if (is_array($value)) {
        return array_map(dump(...), $value);
    }
    if (!is_object($value)) {
        return $value;
    }
    $class = (new ReflectionClass($value))->getShortName();
    if ($class === 'Identifier') {
        return $value->schemaObjectName;
    }
    if ($value instanceof AbstractDataType) {
        return [
            'class' => $class,
            'length' => $value->getLength(),
            'precision' => $value->getPrecision(),
            'scale' => $value->getScale(),
            'fixed' => $value->isFixed(),
            'unsigned' => $value->isUnsigned(),
            'options' => $value->getOptions(),
            'values' => $value->getValues(),
        ];
    }
    return ['class' => $class] + array_map(dump(...), get_object_vars($value));
}

function parse(string $statement): array
{
    try {
        return ['ast' => dump((new Parser(new Lexer()))->getAST($statement))];
    } catch (Throwable $exception) {
        return ['code' => $exception->getCode(), 'message' => $exception->getMessage()];
    }
}

$statements = [];
$directory = 'typo3/sysext/core/Tests/Unit/Database/Schema/Parser';
$files = [...glob($directory . '/*Test.php'), ...glob($directory . '/*/*Test.php')];
foreach ($files as $file) {
    $class = new ReflectionClass('TYPO3\\CMS\\Core\\Tests\\Unit\\' . strtr(substr($file, strlen('typo3/sysext/core/Tests/Unit/'), -4), '/', '\\'));
    foreach ($class->getMethods(ReflectionMethod::IS_STATIC) as $method) {
        if (!str_ends_with($method->getName(), 'Provider')) {
            continue;
        }
        foreach ($method->invoke(null) as $arguments) {
            $fragment = (string)current($arguments);
            foreach (['CREATE TABLE `aTable`(`aField` %s);', 'CREATE TABLE `aTable`(%s);', 'CREATE TABLE `aTable`(`aField` INT(11)) %s;', '%s'] as $statement) {
                $statements[] = sprintf($statement, $fragment);
            }
        }
    }
}

$reader = (new ReflectionClass(SqlReader::class))->newInstanceWithoutConstructor();
$sqlFiles = [];
$files = [
    ...glob('typo3/sysext/*/ext_tables.sql'),
    ...glob('typo3/sysext/core/Resources/Private/Sql/Cache/Backend/*.sql'),
    ...glob('typo3/sysext/core/Tests/Functional/Database/Fixtures/*.sql'),
    ...glob('typo3/sysext/core/Tests/Functional/Database/Fixtures/*/*.sql'),
    'typo3/sysext/core/Tests/Unit/Database/Schema/Fixtures/tablebuilder.sql',
];
foreach ($files as $file) {
    $found = $reader->getCreateTableStatementArray(file_get_contents($file));
    $sqlFiles[] = ['sql' => file_get_contents($file), 'statements' => array_values($found)];
    array_push($statements, ...$found);
}
foreach ([
    '',
    "CREATE TABLE a (\n b int\n);INSERT INTO a VALUES (1);\nCREATE TABLE c (d int);",
    "INSERT INTO a VALUES (1);\ncreate table a (b int);\nCREATE  TABLE a (b int);",
    "CREATE TABLE a (\r\n b int -- comment;\r\n);\r\n",
    "/* one */ CREATE TABLE a (b int);\nCREATE TABLE c (d int);",
    "/*\n * CREATE TABLE a (b int);\n */\nCREATE TABLE c (d int);\n/* open\nCREATE TABLE e (f int);",
    "CREATE TABLE a (b int);\nALTER TABLE a ADD c int",
    "  # comment\n\t-- comment\nCREATE TABLE a (\n# comment\nb int,\n\n);\nCREATE TABLE open (",
] as $sql) {
    $sqlFiles[] = ['sql' => $sql, 'statements' => array_values($reader->getCreateTableStatementArray($sql))];
}

array_push(
    $statements,
    '',
    ';',
    'CREATE',
    'CREATE TABLE',
    'CREATE TABLE a',
    'CREATE TABLE a (b int)',
    'CREATE TABLE a (b int); x',
    'CREATE TABLE a (b int,,);',
    'CREATE TABLE a (b);',
    'CREATE TABLE a (b foo);',
    'CREATE TABLE a (b int foo);',
    'CREATE TABLE a (b int((11)));',
    'CREATE TABLE a (b int(x));',
    'CREATE TABLE a (b varchar);',
    'CREATE TABLE a (b varchar',
    'CREATE TABLE a (b varchar DEFAULT 0, c int, d text);',
    'CREATE TABLE a (b int DEFAULT);',
    'CREATE TABLE a (b int DEFAULT foo NOT NULL);',
    'CREATE TABLE a (b int DEFAULT NOW());',
    'CREATE TABLE a (b int DEFAULT +1);',
    'CREATE TABLE a (b int DEFAULT 99999999999999999999, c double DEFAULT 1e3, d double DEFAULT -0.50);',
    'CREATE TABLE a (b int DEFAULT 1.2.3);',
    'CREATE TABLE a (b datetime(7));',
    'CREATE TABLE a (b time(6), c datetime(-1));',
    'CREATE TABLE a (b datetime DEFAULT CURRENT_TIMESTAMP);',
    'CREATE TABLE a (b datetime DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP);',
    "CREATE TABLE a (b varchar(10) DEFAULT 'it''s \"q\" `b`' COMMENT 'It''s');",
    'CREATE TABLE a (b varchar(10) DEFAULT "x");',
    'CREATE TABLE `a``b` (`c``d` int, `e f` int, KEY `g``h` (`c``d`(3) DESC, `e f` ASC));',
    'CREATE TABLE ä (ö int, ü_1 text);',
    'CREATE TABLE a (1b int);',
    'CREATE TABLE a (b int) ENGINE;',
    'CREATE TABLE a (b int) ENGINE=InnoDB DEFAULT CHARSET=utf8;',
    'CREATE TABLE a (b int) COMMENT \'It\'\'s\' COLLATE utf8_bin;',
    'CREATE TABLE a (b int) PACK_KEYS=5;',
    'CREATE TABLE a (b int) ROW_FORMAT=compact;',
    'CREATE TABLE a (CONSTRAINT x FOREIGN KEY (b) REFERENCES c (d));',
    'CREATE TABLE a (CHECK (b > 0));',
    'CREATE TABLE a (b int, KEY b);',
    'CREATE TABLE a (b int, KEY b ());',
    'CREATE TABLE a (b int, KEY b USING RTREE (b));',
    'CREATE TABLE a (b int, KEY (b) FOO);',
    'CREATE TABLE a (b int, FULLTEXT b (b), FULLTEXT KEY c (b), SPATIAL INDEX d (b));',
    'CREATE TABLE a (b int REFERENCES c (d) ON FOO);',
    'CREATE TABLE a (b int REFERENCES c (d) ON DELETE FOO);',
    'CREATE TABLE a (b int CHARACTER SET utf8);',
    'CREATE TABLE a (b int COLLATE utf8);',
    'CREATE TABLE a (b text CHARACTER utf8);',
    "CREATE TABLE a (b enum());",
    "CREATE TABLE a (b enum('a' 'b'));",
    "CREATE TABLE a (b int COLUMN_FORMAT foo);",
    'CREATE TEMPORARY TABLE a (b int);',
    'CREATE TABLE IF EXISTS a (b int);',
    'CREATE VIEW a AS SELECT 1;',
    'DROP TABLE a;',
    'CREATE TABLE a.b (c int);',
);

$cases = [];
foreach (array_values(array_unique($statements)) as $statement) {
    $cases[] = ['statement' => $statement] + parse($statement);
}

$json = json_encode(['statements' => $cases, 'files' => $sqlFiles], JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRESERVE_ZERO_FRACTION | JSON_THROW_ON_ERROR);
file_put_contents($argv[1], $json . "\n");
printf("%d statements, %d files\n", count($cases), count($sqlFiles));
