<?php

declare(strict_types=1);

require __DIR__ . '/../../../vendor/autoload.php';
require __DIR__ . '/Listeners.php';
require __DIR__ . '/Translator.php';
require __DIR__ . '/YamlWriter.php';

ini_set('memory_limit', '1G');
ini_set('precision', '-1');
ini_set('serialize_precision', '-1');
error_reporting(E_ALL);
set_error_handler(static fn(int $level, string $message) => throw new ErrorException($message, 0, $level));
foreach (['TYPO3' => true, 'LF' => "\n", 'CR' => "\r", 'CRLF' => "\r\n"] as $name => $value) {
    defined($name) || define($name, $value);
}
