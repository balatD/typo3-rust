<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Schema;

use Doctrine\DBAL\Platforms\MariaDBPlatform;
use Doctrine\DBAL\Platforms\PostgreSQLPlatform;
use Doctrine\DBAL\Platforms\SQLitePlatform;
use Doctrine\DBAL\Schema\Schema;
use TYPO3\CMS\Core\Database\Connection;

/**
 * The schema of the test instance as a recording stores it.
 */
final class StoredSchema
{
    /**
     * On SQLite the statements it stores, without caches. On the other systems the system, the
     * version of the server and the statements Doctrine creates the same tables with, in its order.
     */
    public static function statements(Connection $connection): array
    {
        $platform = $connection->getDatabasePlatform();
        if ($platform instanceof SQLitePlatform) {
            return $connection
                ->executeQuery("SELECT sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'cache_%' AND name NOT LIKE 'sqlite_%'")
                ->fetchFirstColumn();
        }
        $tables = [];
        foreach ($connection->createSchemaManager()->introspectSchema()->getTables() as $table) {
            if (!str_starts_with($table->getName(), 'cache_')) {
                $tables[] = $table;
            }
        }
        return [
            'system' => match (true) {
                $platform instanceof MariaDBPlatform => 'mariadb',
                $platform instanceof PostgreSQLPlatform => 'postgres',
                default => 'mysql',
            },
            'version' => $connection->getServerVersion(),
            'statements' => (new Schema($tables))->toSql($platform),
        ];
    }
}
