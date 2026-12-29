<?php

declare(strict_types=1);

/*
 * Migrates outdated TCA of tables that were read without PHP. Reads JSON from stdin, a mapping with
 * the tables, and writes JSON to stdout. No code of an extension is executed.
 *
 * Usage: php migrate.php < tables.json
 */

require __DIR__ . '/bootstrap.php';
require __DIR__ . '/migration.php';

$tables = json_decode((string)stream_get_contents(STDIN), true, 512, JSON_THROW_ON_ERROR);
[$migrated, $messages] = migrate($tables);
// The migration can add tables of others
$migrated = array_intersect_key($migrated, $tables);
fwrite(STDOUT, json_encode(
    ['tables' => (object)$migrated, 'migrations' => array_values($messages)],
    JSON_THROW_ON_ERROR | JSON_PRESERVE_ZERO_FRACTION | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE
));
