<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Schema;

use Doctrine\DBAL\Platforms\PostgreSQLPlatform;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Utility\GeneralUtility;

/**
 * Imports the CSV data sets of an oracle on every system. PostgreSQL stores the times of TYPO3
 * in columns that end at 2147483647 (2038-01-19); later times of a data set become that value
 * there.
 */
trait DataSetsOfTheSystem
{
    public function importCSVDataSet(string $path): void
    {
        $connection = GeneralUtility::makeInstance(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
        if (!$connection->getDatabasePlatform() instanceof PostgreSQLPlatform) {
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
