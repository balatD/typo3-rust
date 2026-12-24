<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Schema;

use TYPO3\CMS\Core\Database\Connection;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Database\Schema\SchemaMigrator;
use TYPO3\CMS\Core\Database\Schema\SqlReader;

/**
 * Reads and replaces the schema of the test instance.
 */
trait SchemaRecording
{
    private function connection(): Connection
    {
        return $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
    }

    /**
     * What SQLite stores, in the order of its creation.
     */
    private function storedSchema(): array
    {
        return $this->connection()
            ->executeQuery("SELECT type, name, tbl_name, sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' ORDER BY rowid")
            ->fetchAllNumeric();
    }

    private function replaceSchema(array $schema): void
    {
        $connection = $this->connection();
        foreach ($this->storedSchema() as [$type, $name]) {
            if ($type === 'table' || $type === 'view') {
                $connection->executeStatement('DROP ' . $type . ' ' . $connection->quoteIdentifier($name));
            }
        }
        foreach ($schema as [, , , $sql]) {
            $connection->executeStatement($sql);
        }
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

    private function write(string $file, array $data): void
    {
        file_put_contents(
            rtrim(ORIGINAL_ROOT, '/') . '/crates/schema/tests/fixtures/' . $file,
            json_encode($data, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRESERVE_ZERO_FRACTION | JSON_THROW_ON_ERROR) . "\n"
        );
    }
}
