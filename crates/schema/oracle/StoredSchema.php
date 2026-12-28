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
     * `$caches` is the beginning of the names of cache tables to include.
     */
    public static function statements(Connection $connection, string $caches = ''): array
    {
        $platform = $connection->getDatabasePlatform();
        if ($platform instanceof SQLitePlatform) {
            $included = $caches === '' ? '' : " OR tbl_name LIKE '" . $caches . "%'";
            return $connection
                ->executeQuery("SELECT sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' AND (tbl_name NOT LIKE 'cache_%'" . $included . ')')
                ->fetchFirstColumn();
        }
        $tables = [];
        foreach ($connection->createSchemaManager()->introspectSchema()->getTables() as $table) {
            if (!str_starts_with($table->getName(), 'cache_') || ($caches !== '' && str_starts_with($table->getName(), $caches))) {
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
