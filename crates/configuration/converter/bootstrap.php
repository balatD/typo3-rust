<?php

declare(strict_types=1);

require __DIR__ . '/../../../vendor/autoload.php';
require __DIR__ . '/Listeners.php';
require __DIR__ . '/Translator.php';
require __DIR__ . '/YamlWriter.php';

// The old names of classes. In a release Composer runs no plugins, so typo3/class-alias-loader has no map.
spl_autoload_register(static function (string $class): void {
    static $aliases = null;
    $aliases ??= array_merge(...array_map(
        static fn(string $file): array => require $file,
        glob(__DIR__ . '/../../../typo3/sysext/*/Migrations/Code/ClassAliasMap.php')
    ));
    $name = $aliases[$class] ?? null;
    if ($name !== null && (class_exists($name) || interface_exists($name))) {
        class_alias($name, $class);
    }
});

ini_set('memory_limit', '1G');
ini_set('precision', '-1');
ini_set('serialize_precision', '-1');
error_reporting(E_ALL);
set_error_handler(static fn(int $level, string $message) => throw new ErrorException($message, 0, $level));
foreach (['TYPO3' => true, 'LF' => "\n", 'CR' => "\r", 'CRLF' => "\r\n"] as $name => $value) {
    defined($name) || define($name, $value);
}
