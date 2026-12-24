<?php

declare(strict_types=1);

/*
 * Records what the converter makes of the system extensions and of two extensions in Extensions/.
 *
 * Usage: Build/Scripts/rustOracle.sh configuration converted
 */

$root = dirname(__DIR__, 3);
$result = [];
foreach ([...glob($root . '/typo3/sysext/*', GLOB_ONLYDIR), ...glob(__DIR__ . '/Extensions/test_conversion*', GLOB_ONLYDIR)] as $directory) {
    $command = [PHP_BINARY, __DIR__ . '/../converter/convert.php', $directory];
    $process = proc_open($command, [1 => ['pipe', 'w']], $pipes);
    $output = json_decode(stream_get_contents($pipes[1]), true, 512, JSON_THROW_ON_ERROR);
    if (proc_close($process) !== 0) {
        throw new RuntimeException($directory . ' is not converted');
    }
    $files = [];
    foreach ($output['files'] as $file) {
        $files[$file['path']] = ['yaml' => $file['yaml'], 'unfinished' => array_map(static fn(array $entry): string => $entry['line'] . ': ' . $entry['reason'], $file['unfinished'])];
    }
    $isTest = str_contains($directory, '/test_conversion');
    if (!$isTest) {
        // The files that only return data are in data/ already
        $files = array_filter($files, static fn(string $path): bool => str_contains($path, '/Overrides/') || str_contains($path, '/TCA/') || $path === 'ext_localconf.yaml', ARRAY_FILTER_USE_KEY);
        if ($output['migrations'] !== []) {
            throw new RuntimeException($directory . ' has outdated TCA');
        }
    }
    unset($output['files']);
    $result[basename($directory)] = ['files' => (object)$files, 'listeners' => $output['listeners']] + ($isTest ? $output : []);
}
file_put_contents($argv[1], json_encode($result, JSON_THROW_ON_ERROR | JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE) . "\n");
