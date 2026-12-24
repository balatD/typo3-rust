<?php

declare(strict_types=1);

/*
 * Translates the PHP configuration of an extension for `typo3-rust convert`, which runs this in a
 * container without network. Writes JSON to stdout and no files.
 *
 * Usage: php convert.php <directory of the extension> [<directory of an extension it needs> …]
 */

use TYPO3\CMS\Core\Configuration\Tca\TcaMigration;
use TYPO3\RustConverter\Kind;
use TYPO3\RustConverter\Listeners;
use TYPO3\RustConverter\Translator;
use TYPO3\RustConverter\YamlWriter;

require __DIR__ . '/bootstrap.php';

// Nothing the classes of the extension print may end up in the result
ob_start();

/**
 * The files TYPO3 loads, with their kind; null where the YAML file has another format.
 */
function kind(string $name): ?Kind
{
    return match (true) {
        $name === 'ext_localconf' => Kind::Localconf,
        str_starts_with($name, 'Configuration/TCA/Overrides/') => Kind::TcaOverrides,
        str_starts_with($name, 'Configuration/SiteConfiguration/Overrides/') => Kind::SiteOverrides,
        str_starts_with($name, 'Configuration/TCA/'), str_starts_with($name, 'Configuration/SiteConfiguration/') => Kind::Table,
        $name === 'Configuration/ContentSecurityPolicies' => null,
        default => Kind::Data,
    };
}

/**
 * Loads the classes of an extension and of the packages in its vendor directory.
 *
 * @return string[] The directories with its own classes
 */
function registerClasses(string $directory): array
{
    $composer = json_decode((string)@file_get_contents($directory . '/composer.json'), true);
    $prefixes = array_map(
        static fn(array|string $paths): array => array_map(static fn(string $path): string => rtrim($directory . '/' . $path, '/'), (array)$paths),
        $composer['autoload']['psr-4'] ?? []
    );
    $own = array_merge([$directory . '/Classes'], ...array_values($prefixes));
    $installed = $directory . '/vendor/composer/autoload_psr4.php';
    if (is_file($installed)) {
        $prefixes += require $installed;
    }
    spl_autoload_register(static function (string $class) use ($prefixes): void {
        foreach ($prefixes as $prefix => $directories) {
            foreach (str_starts_with($class, $prefix) ? $directories : [] as $directory) {
                $file = rtrim($directory, '/') . '/' . str_replace('\\', '/', substr($class, strlen($prefix))) . '.php';
                if (is_file($file)) {
                    require_once $file;
                }
            }
        }
    });
    return array_values(array_unique($own));
}

/**
 * `TcaMigration` with `$get` and `$if` replaced by strings in the meantime.
 *
 * @return array{0: array, 1: string[]} The TCA and the messages
 */
function migrate(array $tca): array
{
    $dynamic = [];
    $replace = static function (mixed $value) use (&$replace, &$dynamic): mixed {
        if (!is_array($value)) {
            return $value;
        }
        if (isset($value['$get']) || isset($value['$if'])) {
            $dynamic[] = $value;
            return "\0" . array_key_last($dynamic) . "\0";
        }
        return array_map($replace, $value);
    };
    $restore = static function (mixed $value) use (&$restore, &$dynamic): mixed {
        if (is_array($value)) {
            return array_map($restore, $value);
        }
        return is_string($value) && preg_match('/^\0(\d+)\0$/', $value, $match) === 1 ? $dynamic[(int)$match[1]] : $value;
    };
    $result = (new TcaMigration())->migrate($replace($tca));
    return [$restore($result->getTca()), $result->getMessages()];
}

/**
 * The columns and types operations add, as if they were tables.
 */
function addedTca(array $operations): array
{
    $tca = [];
    foreach ($operations as $operation) {
        foreach (['operations', 'else'] as $nested) {
            $tca = array_replace_recursive($tca, addedTca($operation[$nested] ?? []));
        }
        if (is_array($operation['addTCAcolumns']['columnArray'] ?? null)) {
            $tca = array_replace_recursive($tca, [$operation['addTCAcolumns']['table'] => ['columns' => $operation['addTCAcolumns']['columnArray']]]);
        }
        $change = $operation['set'] ?? $operation['merge'] ?? $operation['setIfEmpty'] ?? null;
        if ($change !== null) {
            $value = $change['value'];
            foreach (array_reverse($change['path']) as $key) {
                $value = [$key => $value];
            }
            $tca = array_replace_recursive($tca, $value);
        }
    }
    // Parts of columns whose type is unknown say nothing
    foreach ($tca as $table => $definition) {
        $columns = is_array($definition['columns'] ?? null) ? $definition['columns'] : [];
        $tca[$table]['columns'] = array_filter($columns, static fn(mixed $column): bool => is_string($column['config']['type'] ?? null));
    }
    return $tca;
}

$directories = array_slice($argv, 1);
$classDirectories = array_map(registerClasses(...), $directories);
$directory = $directories[0];

$names = [];
$configuration = $directory . '/Configuration';
if (is_dir($configuration)) {
    foreach (new RecursiveIteratorIterator(new RecursiveDirectoryIterator($configuration, FilesystemIterator::SKIP_DOTS)) as $file) {
        if ($file->getExtension() === 'php') {
            $names[] = substr($file->getPathname(), strlen($directory) + 1, -strlen('.php'));
        }
    }
}
if (is_file($directory . '/ext_localconf.php')) {
    $names[] = 'ext_localconf';
}
sort($names);

$notes = [];
$values = [];
$unfinished = [];
$isTranslated = [];
foreach ($names as $name) {
    if ($name === 'Configuration/Services') {
        $notes[] = 'Configuration/Services.php: services are Rust code, there is no YAML file for it. Event listeners it registers are not in the list.';
        continue;
    }
    if (preg_match('#^Configuration/(TCA|SiteConfiguration)/(Overrides/)?[^/]+$#', $name) !== 1 && preg_match('#^Configuration/(TCA|SiteConfiguration)/#', $name) === 1) {
        $notes[] = $name . '.php: TYPO3 does not load files in this directory. Take over what other files use from it.';
        continue;
    }
    $kind = kind($name);
    if ($kind === null) {
        $notes[] = $name . '.php: write ' . $name . '.yaml by hand, with "mutations" as in the csp.yaml of a site.';
        continue;
    }
    $translator = new Translator($kind);
    try {
        $values[$name] = $translator->translate((string)file_get_contents($directory . '/' . $name . '.php'));
        $unfinished[$name] = $translator->unfinished;
    } catch (Throwable $exception) {
        $entry = ['line' => $exception instanceof PhpParser\Error ? max(1, $exception->getStartLine()) : 1, 'reason' => $exception->getMessage(), 'source' => ''];
        $values[$name] = $kind->hasOperations() ? [['$unfinished' => $entry]] : ['$unfinished' => [$entry]];
        $unfinished[$name] = [$entry];
    }
    $isTranslated[$name] = $kind;
}

// The own tables are migrated as one TCA, as some migrations look at other tables
$migrations = [];
$tables = [];
foreach ($isTranslated as $name => $kind) {
    if ($kind === Kind::Table && str_starts_with($name, 'Configuration/TCA/')) {
        if ($unfinished[$name] === [] && is_array($values[$name])) {
            $tables[basename($name)] = $values[$name];
        } else {
            $notes[] = $name . '.php: not checked for outdated TCA, because it is not finished.';
        }
    }
}
if ($tables !== []) {
    try {
        [$migrated, $migrations] = migrate($tables);
        foreach ($migrated as $table => $definition) {
            $values['Configuration/TCA/' . $table] = $definition;
        }
        foreach (array_diff_key($tables, $migrated) as $table => $_) {
            unset($values['Configuration/TCA/' . $table]);
        }
    } catch (Throwable $exception) {
        $notes[] = 'Configuration/TCA: outdated TCA is not migrated: ' . $exception->getMessage();
    }
}
$overrideMigrations = [];
$hasOverrides = false;
foreach ($isTranslated as $name => $kind) {
    if ($kind !== Kind::TcaOverrides) {
        continue;
    }
    $hasOverrides = true;
    try {
        foreach (migrate(addedTca($values[$name]))[1] as $message) {
            $overrideMigrations[] = $name . '.php: ' . $message;
        }
    } catch (Throwable $exception) {
        $overrideMigrations[] = $name . '.php: not checked: ' . $exception->getMessage();
    }
}

if (is_file($directory . '/ext_tables.php')) {
    $notes[] = 'ext_tables.php: not used. Settings of TYPO3_CONF_VARS belong in ext_localconf.yaml, tables in Configuration/TCA.';
}
if (is_file($directory . '/ext_emconf.php')) {
    $notes[] = 'ext_emconf.php: not used. The composer.json needs "version" and extra.typo3/cms.Package.providesPackages.';
}

$listeners = new Listeners($directory, $classDirectories[0]);
array_push($notes, ...$listeners->notes);

$files = [];
foreach ($values as $name => $value) {
    $kind = $isTranslated[$name] ?? Kind::Table;
    $files[] = [
        'path' => $name . '.yaml',
        'yaml' => YamlWriter::dump($value, $kind !== Kind::Data),
        'value' => $value,
        'unfinished' => $unfinished[$name] ?? [],
    ];
}
$json = json_encode([
    'files' => $files,
    'migrations' => array_values($migrations),
    'hasOverrides' => $hasOverrides,
    'overrideMigrations' => $overrideMigrations,
    'notes' => $notes,
    'listeners' => $listeners->listeners,
], JSON_THROW_ON_ERROR | JSON_PRESERVE_ZERO_FRACTION | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE);
while (ob_get_level() > 0) {
    ob_end_clean();
}
fwrite(STDOUT, $json);
