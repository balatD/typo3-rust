<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Schema;

use Doctrine\DBAL\Platforms\MariaDBPlatform;
use Doctrine\DBAL\Platforms\MySQLPlatform;
use Doctrine\DBAL\Platforms\PostgreSQLPlatform;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Utility\GeneralUtility;

/**
 * Imports the CSV data sets of an oracle on every system. PostgreSQL stores the times of TYPO3
 * in columns that end at 2147483647 (2038-01-19); later times of a data set become that value
 * there. On MySQL the tests of a class start with fresh counters, as on the other systems.
 */
trait DataSetsOfTheSystem
{
    /**
     * A time of a record an oracle inserts itself.
     */
    protected static function timeOfTheSystem(int $time): int
    {
        return getenv('typo3DatabaseDriver') === 'pdo_pgsql' ? min($time, 2147483647) : $time;
    }

    public function importCSVDataSet(string $path): void
    {
        $connection = GeneralUtility::makeInstance(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
        $platform = $connection->getDatabasePlatform();
        if ($platform instanceof MySQLPlatform && !$platform instanceof MariaDBPlatform) {
            // The testing framework empties the tables before a test by what information_schema
            // says about their counters. MySQL 8 answers that from a cache, so a table that is
            // empty again keeps its counter, and the next test of the class starts with uid 2.
            $connection->executeStatement('SET GLOBAL information_schema_stats_expiry = 0');
            $connection->executeStatement('SET SESSION information_schema_stats_expiry = 0');
        }
        if (!$platform instanceof PostgreSQLPlatform) {
            parent::importCSVDataSet($path);
            return;
        }
        $limited = preg_replace_callback(
            '/(?<=^|,)"?(\d{10,})"?(?=,|$)/m',
            static fn(array $found): string => (int)$found[1] > 2147483647 ? '2147483647' : $found[0],
            file_get_contents($path)
        );
        $file = tempnam(sys_get_temp_dir(), 'dataset') . '.csv';
        file_put_contents($file, $limited);
        try {
            parent::importCSVDataSet($file);
        } finally {
            unlink($file);
        }
    }
}
