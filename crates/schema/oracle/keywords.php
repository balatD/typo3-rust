<?php

declare(strict_types=1);

/**
 * Writes the reserved words of Doctrine DBAL, which decide whether a column of an index is quoted.
 *
 * Usage: docker run --rm -v "$PWD":/app -w /app php:8.3-cli php crates/schema/oracle/keywords.php
 */

require dirname(__DIR__, 3) . '/vendor/autoload.php';

foreach (['MySQL', 'MySQL80', 'MySQL84', 'MariaDB', 'MariaDB117', 'MariaDB123', 'PostgreSQL'] as $name) {
    $list = new ('Doctrine\\DBAL\\Platforms\\Keywords\\' . $name . 'Keywords')();
    $keywords = (new ReflectionMethod($list, 'getKeywords'))->invoke($list);
    $keywords = array_values(array_unique(array_map(strtoupper(...), $keywords)));
    sort($keywords);
    file_put_contents(dirname(__DIR__) . '/src/keywords/' . strtolower($name) . '.txt', implode("\n", $keywords) . "\n");
}
