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

use TYPO3\RustConverter\Kind;
use TYPO3\RustConverter\Translator;
use TYPO3\RustConverter\YamlWriter;

require __DIR__ . '/../converter/bootstrap.php';

function plain(mixed $value): mixed
{
    return is_array($value) ? array_map(plain(...), $value) : ($value instanceof BackedEnum ? $value->value : $value);
}

$root = dirname(__DIR__, 3);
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
    $translator = new Translator(Kind::Data);
    $value = $translator->translate(file_get_contents($file));
    if ($translator->unfinished !== []) {
        $codeFiles[] = $name . '.php: ' . $translator->unfinished[0]['reason'] . ' in line ' . $translator->unfinished[0]['line'];
        continue;
    }
    if ($value !== plain(require $file)) {
        throw new RuntimeException($name . ' is not translated correctly');
    }
    $yaml = YamlWriter::dump($value, false);
    $target = $root . '/crates/configuration/data/' . $name . '.yaml';
    is_dir(dirname($target)) || mkdir(dirname($target), 0777, true);
    file_put_contents($target, '# Generated from typo3/sysext/' . $name . ".php by oracle/convert.php\n" . $yaml);
    $values[$name] = $value;
}
file_put_contents($root . '/crates/configuration/oracle/code.txt', implode("\n", $codeFiles) . "\n");
file_put_contents(
    $root . '/crates/configuration/tests/fixtures/files.json',
    json_encode($values, JSON_THROW_ON_ERROR | JSON_PRESERVE_ZERO_FRACTION | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE) . "\n"
);
echo count($values), ' files converted, ', count($codeFiles), " files with code\n";
