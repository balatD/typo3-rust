<?php

declare(strict_types=1);

/*
 * Records the results of the function calls in functions.txt in several time zones.
 *
 * Usage: Build/Scripts/rustOracle.sh configuration functions
 */

require dirname(__DIR__, 3) . '/vendor/autoload.php';
$calls = file(__DIR__ . '/functions.txt', FILE_IGNORE_NEW_LINES);
$result = [];
foreach (['UTC', 'Europe/Berlin', 'America/New_York', 'Asia/Kolkata', 'Australia/Lord_Howe'] as $zone) {
    date_default_timezone_set($zone);
    foreach ($calls as $call) {
        $result[$zone][$call] = eval('return ' . $call . ';');
    }
}
file_put_contents($argv[1], json_encode($result, JSON_THROW_ON_ERROR | JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE) . "\n");
