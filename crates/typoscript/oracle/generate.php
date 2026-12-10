<?php

declare(strict_types=1);

/*
 * Runs TypoScript sources through the upstream PHP LossyTokenizer + AstBuilder
 * and records RootNode::toArray() as the expected output for the Rust port.
 *
 * Usage: Build/Scripts/rustOracle.sh typoscript
 */

use Psr\EventDispatcher\EventDispatcherInterface;
use TYPO3\CMS\Core\TypoScript\AST\AstBuilder;
use TYPO3\CMS\Core\TypoScript\AST\Node\RootNode;
use TYPO3\CMS\Core\TypoScript\Tokenizer\LossyTokenizer;

$root = dirname(__DIR__, 3);
require $root . '/vendor/autoload.php';

$cases = [];

$testDir = $root . '/typo3/sysext/core/Tests/Unit/TypoScript';
$files = new RecursiveIteratorIterator(new RecursiveDirectoryIterator($testDir, FilesystemIterator::SKIP_DOTS));
foreach ($files as $file) {
    if (!str_ends_with($file->getFilename(), 'Test.php')) {
        continue;
    }
    $relative = substr($file->getPathname(), strlen($root . '/typo3/sysext/core/Tests/'), -4);
    $class = 'TYPO3\\CMS\\Core\\Tests\\' . str_replace('/', '\\', $relative);
    foreach ((new ReflectionClass($class))->getMethods(ReflectionMethod::IS_STATIC) as $method) {
        if (!str_ends_with($method->getName(), 'DataProvider')) {
            continue;
        }
        foreach ($method->invoke(null) as $name => $arguments) {
            if (!is_string($arguments[0] ?? null)) {
                continue;
            }
            $constants = $method->getName() === 'buildConstantDataProvider' ? $arguments[1] : [];
            $cases[] = [
                'name' => $relative . '::' . $method->getName() . ' ' . $name,
                'source' => $arguments[0],
                'constants' => (object)$constants,
            ];
        }
    }
}

$sysext = $root . '/typo3/sysext';
$files = new RecursiveIteratorIterator(new RecursiveDirectoryIterator($sysext, FilesystemIterator::SKIP_DOTS));
$paths = [];
foreach ($files as $file) {
    if (preg_match('/\.(typoscript|tsconfig)$/', $file->getFilename())) {
        $paths[] = $file->getPathname();
    }
}
sort($paths);
foreach ($paths as $path) {
    $cases[] = [
        'name' => substr($path, strlen($root) + 1),
        'source' => file_get_contents($path),
        'constants' => (object)[],
    ];
}

foreach (require __DIR__ . '/edge-cases.php' as $name => $source) {
    $cases[] = [
        'name' => 'edge-cases ' . $name,
        'source' => $source,
        'constants' => (object)[],
    ];
}

$eventDispatcher = new class () implements EventDispatcherInterface {
    public function dispatch(object $event): object
    {
        return $event;
    }
};
$tokenizer = new LossyTokenizer();
$astBuilder = new AstBuilder($eventDispatcher);

$toPairs = static function (array $array) use (&$toPairs): array {
    $pairs = [];
    foreach ($array as $key => $value) {
        $pairs[] = [(string)$key, is_array($value) ? $toPairs($value) : $value];
    }
    return $pairs;
};

$out = [];
$skipped = 0;
foreach ($cases as $case) {
    // getEnv() reads the PHP process environment, which differs from the Rust test process.
    if (!mb_check_encoding($case['source'], 'UTF-8') || str_contains($case['source'], 'getEnv')) {
        $skipped++;
        continue;
    }
    try {
        $ast = $astBuilder->build($tokenizer->tokenize($case['source']), new RootNode(), (array)$case['constants']);
        $case['result'] = $toPairs($ast->toArray());
    } catch (Throwable $e) {
        $case['error'] = $e->getCode();
    }
    $out[] = $case;
}

file_put_contents(
    $argv[1],
    json_encode($out, JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR) . "\n"
);
fwrite(STDERR, sprintf("%d cases written, %d skipped\n", count($out), $skipped));
