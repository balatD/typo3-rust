<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Schema;

/**
 * The statements the oracles run between requests are written for SQLite. They are part of
 * the recording, so each system gets them in its own form.
 */
final class SqlOfTheSystem
{
    public static function statement(string $sql): string
    {
        $driver = getenv('typo3DatabaseDriver') ?: 'pdo_sqlite';
        if ($driver === 'pdo_pgsql') {
            // PostgreSQL folds a name without quotes to lower case
            return preg_replace('/(?<!["\w])(TSconfig|groupMods|groupName|userMods|SYS_LASTCHANGED|CType)(?!["\w])/', '"$1"', $sql);
        }
        if ($driver !== 'pdo_sqlite') {
            // MariaDB and MySQL read "||" as "or"
            return preg_replace('/\b(\w+) \|\| (\'(?:[^\']|\'\')*\')/', 'CONCAT($1, $2)', $sql);
        }
        return $sql;
    }
}
