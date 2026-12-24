<?php

declare(strict_types=1);

/*
 * Converts the configuration files of the system extensions that only return data to
 * crates/configuration/data/<extension key>/, records their values in
 * crates/configuration/tests/fixtures/files.json and lists the files with code in
 * crates/configuration/oracle/code.txt.
 *
 * Usage: docker run --rm -v "$PWD":/app -w /app php:8.3-cli php crates/configuration/oracle/convert.php
 */

use PhpParser\Node;
use PhpParser\Node\Expr;
use PhpParser\Node\Scalar;
use PhpParser\Node\Stmt;
use PhpParser\ParserFactory;
use Symfony\Component\Yaml\Yaml;

require __DIR__ . '/../../../vendor/autoload.php';

ini_set('precision', '-1');
ini_set('serialize_precision', '-1');
error_reporting(E_ALL);
set_error_handler(static fn(int $level, string $message) => throw new ErrorException($message, 0, $level));
defined('TYPO3') || define('TYPO3', true);

/**
 * The first thing in a file that is not data, or null.
 */
function findCode(Node $node): ?string
{
    $children = match (true) {
        $node instanceof Stmt\Declare_, $node instanceof Stmt\Use_, $node instanceof Stmt\Nop,
        $node instanceof Scalar\String_, $node instanceof Scalar\Int_, $node instanceof Scalar\Float_,
        // The PHP_* constants depend on the machine
        $node instanceof Expr\ConstFetch && preg_match('#^(?!PHP_|DIRECTORY_|PATH_)|^PHP_INT_#', $node->name->toString()) === 1 => [],
        $node instanceof Stmt\Return_ => [$node->expr],
        $node instanceof Expr\Array_ => $node->items,
        $node instanceof Node\ArrayItem => $node->unpack || $node->byRef ? null : array_filter([$node->key, $node->value]),
        $node instanceof Expr\ClassConstFetch => $node->class instanceof Node\Name && $node->name instanceof Node\Identifier ? [] : null,
        // Foo::Bar->value
        $node instanceof Expr\PropertyFetch => $node->var instanceof Expr\ClassConstFetch && $node->name instanceof Node\Identifier ? [$node->var] : null,
        $node instanceof Expr\BinaryOp\Concat, $node instanceof Expr\BinaryOp\BitwiseOr, $node instanceof Expr\BinaryOp\Plus,
        $node instanceof Expr\BinaryOp\Minus, $node instanceof Expr\BinaryOp\Mul, $node instanceof Expr\BinaryOp\Div,
        $node instanceof Expr\BinaryOp\BitwiseAnd => [$node->left, $node->right],
        $node instanceof Expr\Cast, $node instanceof Expr\UnaryMinus, $node instanceof Expr\BitwiseNot => [$node->expr],
        default => null,
    };
    if ($children === null) {
        return $node->getType() . ' in line ' . $node->getStartLine();
    }
    foreach ($children as $child) {
        if (($code = findCode($child)) !== null) {
            return $code;
        }
    }
    return null;
}

function plain(mixed $value): mixed
{
    return match (true) {
        is_array($value) => array_map(plain(...), $value),
        $value instanceof BackedEnum => $value->value,
        is_object($value), is_resource($value) => throw new RuntimeException(get_debug_type($value) . ' is not data'),
        default => $value,
    };
}

/**
 * Writes a string with line breaks on several lines.
 */
function wrapLines(string $yaml): string
{
    return preg_replace_callback('/^((?:- | )*)(.*?: )?"((?:[^"\\\\]++|\\\\.)*+)"$/m', static function (array $match): string {
        $break = "\\\n" . str_repeat(' ', strlen($match[1]) + 2);
        $text = preg_replace_callback('/\\\\(.)( ?)/', static fn(array $escape): string => match (true) {
            $escape[1] !== 'n' => $escape[0],
            default => '\\n' . $break . ($escape[2] === '' ? '' : '\\ '),
        }, $match[3]);
        return $text === $match[3] ? $match[0] : $match[1] . $match[2] . '"' . $break . $text . '"';
    }, $yaml);
}

$root = dirname(__DIR__, 3);
$parser = (new ParserFactory())->createForNewestSupportedVersion();
$values = [];
$codeFiles = [];
$files = new RegexIterator(
    new RecursiveIteratorIterator(new RecursiveDirectoryIterator($root . '/typo3/sysext', FilesystemIterator::SKIP_DOTS)),
    '#^' . preg_quote($root, '#') . '/typo3/sysext/[^/]+/Configuration/.+\.php$#'
);
$files = array_keys(iterator_to_array($files));
sort($files);
foreach ($files as $file) {
    $name = substr($file, strlen($root . '/typo3/sysext/'), -4);
    $code = null;
    $statements = $parser->parse(file_get_contents($file));
    foreach ($statements as $statement) {
        $code ??= findCode($statement);
    }
    if (!end($statements) instanceof Stmt\Return_) {
        $code ??= 'returns nothing';
    }
    if ($code !== null) {
        $codeFiles[] = $name . '.php: ' . $code;
        continue;
    }
    $value = plain(require $file);
    $yaml = Yaml::dump(
        $value,
        99,
        2,
        Yaml::DUMP_EMPTY_ARRAY_AS_SEQUENCE | Yaml::DUMP_COMPACT_NESTED_MAPPING | Yaml::DUMP_EXCEPTION_ON_INVALID_TYPE
    );
    if (Yaml::parse($yaml) !== $value) {
        throw new RuntimeException($name . ' does not survive as YAML');
    }
    $target = $root . '/crates/configuration/data/' . $name . '.yaml';
    is_dir(dirname($target)) || mkdir(dirname($target), 0777, true);
    file_put_contents($target, '# Generated from typo3/sysext/' . $name . ".php by oracle/convert.php\n" . rtrim(wrapLines($yaml)) . "\n");
    $values[$name] = $value;
}
file_put_contents($root . '/crates/configuration/oracle/code.txt', implode("\n", $codeFiles) . "\n");
file_put_contents(
    $root . '/crates/configuration/tests/fixtures/files.json',
    json_encode($values, JSON_THROW_ON_ERROR | JSON_PRESERVE_ZERO_FRACTION | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE) . "\n"
);
echo count($values), ' files converted, ', count($codeFiles), " files with code\n";
