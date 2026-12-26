<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Schema;

use Doctrine\DBAL\Platforms\PostgreSQLPlatform;
use Doctrine\DBAL\Platforms\SQLitePlatform;
use TYPO3\CMS\Core\Database\Connection;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Database\Schema\SchemaMigrator;
use TYPO3\CMS\Core\Database\Schema\SqlReader;

/**
 * Reads and replaces the schema of the test instance.
 */
trait SchemaRecording
{
    /** Lists by table, which is the first column. Every value is a text, so that drivers do not matter. */
    private const POSTGRES_SCHEMA = [
        'columns' => "SELECT table_name::text, column_name::text, column_default::text, is_nullable::text, udt_name::text, character_maximum_length::text, numeric_precision::text, numeric_scale::text, datetime_precision::text, is_identity::text, identity_generation::text FROM information_schema.columns WHERE table_schema = 'public' ORDER BY table_name, ordinal_position",
        'indexes' => "SELECT tablename::text, indexname::text, indexdef FROM pg_indexes WHERE schemaname = 'public' ORDER BY tablename, indexname",
        'constraints' => "SELECT conrelid::regclass::text, conname::text, contype::text, pg_get_constraintdef(oid) FROM pg_constraint WHERE connamespace = 'public'::regnamespace AND contype <> 'n' ORDER BY 1, 2",
        'comments' => "SELECT c.relname::text, COALESCE(a.attname::text, ''), d.description FROM pg_description d JOIN pg_class c ON c.oid = d.objoid AND d.classoid = 'pg_class'::regclass LEFT JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum = d.objsubid AND d.objsubid > 0 WHERE c.relnamespace = 'public'::regnamespace ORDER BY 1, 2",
        'sequences' => "SELECT t.relname::text, s.relname::text, q.data_type::text, q.start_value::text, q.increment_by::text FROM pg_class s JOIN pg_depend d ON d.objid = s.oid AND d.classid = 'pg_class'::regclass AND d.refclassid = 'pg_class'::regclass AND d.deptype IN ('a', 'i') JOIN pg_class t ON t.oid = d.refobjid JOIN pg_sequences q ON q.schemaname = 'public' AND q.sequencename = s.relname WHERE s.relkind = 'S' AND s.relnamespace = 'public'::regnamespace ORDER BY 1, 2",
    ];

    private function connection(): Connection
    {
        return $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
    }

    private function isSqlite(): bool
    {
        return $this->connection()->getDatabasePlatform() instanceof SQLitePlatform;
    }

    private function isPostgres(): bool
    {
        return $this->connection()->getDatabasePlatform() instanceof PostgreSQLPlatform;
    }

    /**
     * "mariadb", "mysql" or "postgres" and the version of the server as the test services name it.
     */
    private function system(): array
    {
        $version = $this->connection()->getServerVersion();
        $system = $this->isPostgres() ? 'postgres' : (stripos($version, 'mariadb') !== false ? 'mariadb' : 'mysql');
        preg_match('/(\d+)\.(\d+)/', preg_replace('/^5\.5\.5-/', '', $version), $numbers);
        return [$system, $system === 'postgres' ? $numbers[1] : $numbers[1] . '.' . $numbers[2]];
    }

    /**
     * What the database stores: on SQLite its statements in the order of creation, on MariaDB and
     * MySQL `SHOW CREATE TABLE`, on PostgreSQL the lists of POSTGRES_SCHEMA of each table. The Rust tests read it
     * in the same way.
     */
    private function storedSchema(): array
    {
        $connection = $this->connection();
        if ($this->isSqlite()) {
            return $connection
                ->executeQuery("SELECT type, name, tbl_name, sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' ORDER BY rowid")
                ->fetchAllNumeric();
        }
        $schema = [];
        if (!$this->isPostgres()) {
            foreach ($this->tableNames() as [$name, $type]) {
                $row = $connection->executeQuery('SHOW CREATE TABLE ' . $connection->quoteIdentifier($name))->fetchNumeric();
                $schema[] = [$type === 'VIEW' ? 'view' : 'table', $name, $row[1]];
            }
            return $schema;
        }
        $lists = [];
        foreach (self::POSTGRES_SCHEMA as $list => $sql) {
            foreach ($connection->executeQuery($sql)->fetchAllNumeric() as $row) {
                $lists[array_shift($row)][$list][] = $row;
            }
        }
        foreach ($this->tableNames() as [$name, $type]) {
            $schema[] = [$type === 'VIEW' ? 'view' : 'table', $name, $type === 'VIEW' ? null : $lists[$name]];
        }
        return $schema;
    }

    private function tableNames(): array
    {
        $sql = $this->isPostgres()
            ? "SELECT table_name::text, table_type::text FROM information_schema.tables WHERE table_schema = 'public' ORDER BY table_name"
            : 'SELECT TABLE_NAME, TABLE_TYPE FROM information_schema.TABLES WHERE TABLE_SCHEMA = DATABASE() ORDER BY TABLE_NAME';
        return $this->connection()->executeQuery($sql)->fetchAllNumeric();
    }

    /**
     * $schema: on SQLite what storedSchema() returned, elsewhere statements.
     */
    private function replaceSchema(array $schema): void
    {
        $connection = $this->connection();
        if (!$this->isSqlite()) {
            foreach ($this->tableNames() as [$name, $type]) {
                $connection->executeStatement('DROP ' . ($type === 'VIEW' ? 'VIEW IF EXISTS ' : 'TABLE IF EXISTS ') . $connection->quoteIdentifier($name) . ($this->isPostgres() ? ' CASCADE' : ''));
            }
            foreach ($schema as $sql) {
                $connection->executeStatement($sql);
            }
            return;
        }
        foreach ($this->storedSchema() as [$type, $name]) {
            if ($type === 'table' || $type === 'view') {
                $connection->executeStatement('DROP ' . $type . ' ' . $connection->quoteIdentifier($name));
            }
        }
        foreach ($schema as [, , , $sql]) {
            $connection->executeStatement($sql);
        }
    }

    /**
     * The statements in the order the original runs them, each with its error.
     */
    private static function pairs(array $result): array
    {
        return array_map(null, array_map(strval(...), array_keys($result)), array_values($result));
    }

    private function statements(string $sql): array
    {
        return $this->get(SqlReader::class)->getCreateTableStatementArray($sql);
    }

    /**
     * What an update does not change, without the renaming of unused tables and fields.
     */
    private function differences(SchemaMigrator $migrator, array $statements): array
    {
        $platform = $this->connection()->getDatabasePlatform();
        $declaration = static fn($column): string => trim($platform->getColumnDeclarationSQL('', $column->toArray()));
        $diff = $migrator->getSchemaDiffs($statements)[ConnectionPool::DEFAULT_CONNECTION_NAME];
        $differences = ['droppedTables' => [], 'tables' => []];
        foreach ($diff->getDroppedTables() as $table) {
            $differences['droppedTables'][] = $table->getName();
        }
        foreach ($diff->getAlteredTables() as $table) {
            $changed = [];
            foreach ($table->getChangedColumns() as $column) {
                $changed[$column->getOldColumn()->getName()] = [$declaration($column->getOldColumn()), $declaration($column->getNewColumn())];
            }
            $names = static fn(array $assets): array => array_values(array_map(static fn($asset): string => $asset->getName(), $assets));
            $entry = array_filter([
                'changedColumns' => $changed,
                'addedColumns' => $names($table->getAddedColumns()),
                'droppedColumns' => $names($table->getDroppedColumns()),
                'addedIndexes' => $names($table->getAddedIndexes()),
                'modifiedIndexes' => $names($table->getModifiedIndexes()),
                'droppedIndexes' => $names($table->getDroppedIndexes()),
                'renamedIndexes' => array_map(static fn($index): string => $index->getName(), $table->getRenamedIndexes()),
            ]);
            if ($entry !== []) {
                $differences['tables'][$table->getOldTable()->getName()] = $entry;
            }
        }
        $differences['tables'] = (object)$differences['tables'];
        return $differences;
    }

    /**
     * On other systems than SQLite the recording of one server, which `merge.py` adds to the
     * fixture of its system.
     */
    private function write(string $file, array $data): void
    {
        if (!$this->isSqlite()) {
            [$system, $version] = $this->system();
            $file = str_replace('.json', '.server.json', $file);
            $options = $this->connection()->getParams()['defaultTableOptions'] ?? [];
            $data = ['system' => $system, 'version' => $version, 'defaultTableOptions' => (object)$options, 'data' => $data];
        }
        file_put_contents(
            rtrim(ORIGINAL_ROOT, '/') . '/crates/schema/tests/fixtures/' . $file,
            json_encode($data, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRESERVE_ZERO_FRACTION | JSON_THROW_ON_ERROR) . "\n"
        );
    }
}
