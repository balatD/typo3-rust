<?php

declare(strict_types=1);

/**
 * Runs the scenarios of crates/database/oracle/scenarios/*.json with TYPO3's Connection,
 * QueryBuilder and ExpressionBuilder on every database system and records what they answer:
 * the SQL text, the rows with the types the PHP driver returns, affected rows, generated ids,
 * and the class and code of exceptions.
 *
 * Usage: Build/Scripts/rustDatabaseOracle.sh (the services of rustDatabases.sh have to run)
 *
 * Answers that are equal on several systems are stored once with the names of the systems.
 */

use Doctrine\DBAL\ParameterType;
use Doctrine\DBAL\Platforms\TrimMode;
use Doctrine\DBAL\Types\Type;
use TYPO3\CMS\Core\Database\Connection;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Database\Middleware\CustomPdoDriverResultMiddleware;
use TYPO3\CMS\Core\Database\Middleware\CustomPlatformDriverMiddleware;
use TYPO3\CMS\Core\Cache\Backend\NullBackend;
use TYPO3\CMS\Core\Cache\CacheManager;
use TYPO3\CMS\Core\Cache\Frontend\VariableFrontend;
use TYPO3\CMS\Core\Database\Query\QueryBuilder;
use TYPO3\CMS\Core\Database\Query\Restriction\AbstractRestrictionContainer;
use TYPO3\CMS\Core\Package\Cache\PackageDependentCacheIdentifier;
use TYPO3\CMS\Core\Utility\GeneralUtility;

require __DIR__ . '/../../../vendor/autoload.php';

// The driver middlewares of DefaultConfiguration.php, without the service container.
final class Pool extends ConnectionPool
{
    protected function getDriverMiddlewares(string $connectionName, array $connectionParams): array
    {
        return [new CustomPlatformDriverMiddleware(), new CustomPdoDriverResultMiddleware()];
    }
}

// Queries of the scenarios get no restrictions; those are SQL of their own, recorded elsewhere.
final class NoRestrictions extends AbstractRestrictionContainer
{
}

/** What `Connection::getSchemaInformation()` asks the service container for. */
function services(): void
{
    $caches = new CacheManager();
    $configuration = ['frontend' => VariableFrontend::class, 'backend' => NullBackend::class];
    $caches->setCacheConfigurations(['runtime' => $configuration, 'database_schema' => $configuration]);
    GeneralUtility::setSingletonInstance(CacheManager::class, $caches);
}

function schemaInformationIdentifiers(): void
{
    GeneralUtility::purgeInstances();
    $class = new \ReflectionClass(PackageDependentCacheIdentifier::class);
    for ($i = 0; $i < 20; $i++) {
        $identifier = $class->newInstanceWithoutConstructor();
        $class->getProperty('baseIdentifier')->setValue($identifier, 'oracle');
        GeneralUtility::addInstance(PackageDependentCacheIdentifier::class, $identifier);
    }
    services();
}

const HOST = 'host.docker.internal';
const SYSTEMS = [
    'sqlite' => ['driver' => 'pdo_sqlite', 'family' => 'sqlite'],
    'mariadb-10.4' => ['driver' => 'mysqli', 'port' => 13310, 'family' => 'mysql'],
    'mariadb-10.4-pdo' => ['driver' => 'pdo_mysql', 'port' => 13310, 'family' => 'mysql'],
    'mariadb-11.8' => ['driver' => 'mysqli', 'port' => 13311, 'family' => 'mysql'],
    'mysql-8.0' => ['driver' => 'mysqli', 'port' => 13320, 'family' => 'mysql'],
    'mysql-8.4' => ['driver' => 'mysqli', 'port' => 13321, 'family' => 'mysql'],
    'mysql-8.4-pdo' => ['driver' => 'pdo_mysql', 'port' => 13321, 'family' => 'mysql'],
    'postgres-10' => ['driver' => 'pdo_pgsql', 'port' => 13330, 'family' => 'postgres'],
    'postgres-18' => ['driver' => 'pdo_pgsql', 'port' => 13331, 'family' => 'postgres'],
];

function connect(array $system, string $database): Connection
{
    $params = match ($system['family']) {
        'sqlite' => ['driver' => 'pdo_sqlite', 'path' => $database],
        'mysql' => [
            'driver' => $system['driver'], 'host' => HOST, 'port' => $system['port'], 'user' => 'root',
            'password' => 'typo3rust', 'dbname' => $database, 'charset' => 'utf8mb4',
        ],
        'postgres' => [
            'driver' => 'pdo_pgsql', 'host' => HOST, 'port' => $system['port'], 'user' => 'typo3rust',
            'password' => 'typo3rust', 'dbname' => $database, 'charset' => 'utf8',
        ],
    };
    $GLOBALS['TYPO3_CONF_VARS']['DB'] = ['Connections' => ['Default' => $params]];
    $pool = new Pool(NoRestrictions::class);
    $pool->resetConnections();
    return $pool->getConnectionByName('Default');
}

/** A value of a scenario: `{"$bytes": "00ff"}` is a string of these bytes, bound as large object. */
function value(mixed $value): mixed
{
    if (is_array($value) && isset($value['$bytes'])) {
        return hex2bin($value['$bytes']);
    }
    if (is_array($value) && isset($value['$repeat'])) {
        return str_repeat($value['$repeat'][0], $value['$repeat'][1]);
    }
    return $value;
}

function type(mixed $value): ParameterType
{
    return match (true) {
        is_array($value) && isset($value['$bytes']) => ParameterType::LARGE_OBJECT,
        is_int($value) => ParameterType::INTEGER,
        is_bool($value) => ParameterType::BOOLEAN,
        $value === null => ParameterType::NULL,
        default => ParameterType::STRING,
    };
}

function values(array $row): array
{
    return array_map(value(...), $row);
}

function types(array $row): array
{
    return array_map(type(...), $row);
}

/** A result value with its PHP type. */
function recorded(mixed $value): mixed
{
    return match (true) {
        is_float($value) => ['$float' => var_export($value, true)],
        is_string($value) && !mb_check_encoding($value, 'UTF-8') => ['$bytes' => bin2hex($value)],
        default => $value,
    };
}

function rows(array $rows): array
{
    return array_map(static fn(array $row): array => array_map(recorded(...), $row), $rows);
}

/** An operand of an expression: SQL text. */
function operand(QueryBuilder $query, mixed $node): string
{
    if (!is_array($node)) {
        return (string)$node;
    }
    $connection = $query->getConnection();
    return match ($node[0]) {
        'param' => $query->createNamedParameter(value($node[1]), type($node[1])),
        'likeParam' => $query->createNamedParameter($node[1] . $connection->escapeLikeWildcards($node[2]) . $node[3]),
        'id' => $query->quoteIdentifier($node[1]),
        'lit' => $query->expr()->literal(value($node[1])),
        'raw' => $node[1],
        default => expression($query, $node),
    };
}

function expression(QueryBuilder $query, array $node): string
{
    $expr = $query->expr();
    $name = array_shift($node);
    $operand = static fn(mixed $node): string => operand($query, $node);
    return (string)match ($name) {
        'eq', 'neq', 'lt', 'lte', 'gt', 'gte', 'like', 'notLike' => $expr->$name($node[0], $operand($node[1])),
        'in', 'notIn' => $expr->$name($node[0], array_map($operand, $node[1])),
        'isNull', 'isNotNull' => $expr->$name($node[0]),
        'inSet', 'notInSet' => $expr->$name($node[0], $operand($node[1]), $node[2] ?? false),
        'bitAnd' => $expr->bitAnd($node[0], $node[1]),
        'min', 'max', 'avg', 'sum', 'count', 'length' => $expr->$name($node[0], $node[1] ?? null),
        'as' => $expr->as($operand($node[0]), $node[1] ?? ''),
        'concat' => $expr->concat(...array_map($operand, $node[0])),
        'castInt', 'castText' => $expr->$name($operand($node[0]), $node[1] ?? ''),
        'castFieldToTextType' => $query->castFieldToTextType($node[0]),
        'castVarchar' => $expr->castVarchar($operand($node[0]), $node[1] ?? 255, $node[2] ?? ''),
        'trim' => $expr->trim($node[0], constant(TrimMode::class . '::' . ($node[1] ?? 'UNSPECIFIED')), $node[2] ?? null),
        'left', 'right' => $expr->$name(is_int($node[0]) ? $node[0] : $operand($node[0]), $operand($node[1]), $node[2] ?? ''),
        'leftPad', 'rightPad' => $expr->$name($operand($node[0]), is_int($node[1]) ? $node[1] : $operand($node[1]), $operand($node[2]), $node[3] ?? ''),
        'space' => $expr->space(is_int($node[0]) ? $node[0] : $operand($node[0]), $node[1] ?? ''),
        'repeat' => $expr->repeat(is_int($node[0]) ? $node[0] : $operand($node[0]), $operand($node[1]), $node[2] ?? ''),
        'if' => $expr->if($operand($node[0]), $operand($node[1]), $operand($node[2]), $node[3] ?? null),
        'and' => $expr->and(...array_map($operand, $node[0])),
        'or' => $expr->or(...array_map($operand, $node[0])),
    };
}

function select(Connection $connection, array $step): QueryBuilder
{
    $query = $connection->createQueryBuilder();
    $expressions = static fn(array $nodes): array => array_map(static fn(mixed $node): string => operand($query, $node), $nodes);
    if (isset($step['count'])) {
        $query->count($step['count']);
    } elseif (isset($step['selectLiteral'])) {
        $query->selectLiteral(...$expressions($step['selectLiteral']));
    } else {
        $query->select(...$step['select']);
    }
    if (isset($step['addSelect'])) {
        $query->addSelect(...$step['addSelect']);
    }
    $query->from(...$step['from']);
    foreach ($step['joins'] ?? [] as [$kind, $from, $table, $alias, $condition]) {
        $query->$kind($from, $table, $alias, operand($query, $condition));
    }
    if (isset($step['where'])) {
        $query->where(...$expressions($step['where']));
    }
    if (isset($step['groupBy'])) {
        $query->groupBy(...$step['groupBy']);
    }
    foreach ($step['orderBy'] ?? [] as [$field, $direction]) {
        $query->addOrderBy($field, $direction);
    }
    if (isset($step['limit'])) {
        $query->setMaxResults($step['limit']);
    }
    if (isset($step['offset'])) {
        $query->setFirstResult($step['offset']);
    }
    return $query;
}

function lastInsertId(Connection $connection): mixed
{
    try {
        return $connection->lastInsertId();
    } catch (\Throwable $exception) {
        return ['$error' => (new \ReflectionClass($exception))->getShortName()];
    }
}

function step(Connection $connection, array $step, string $family): array
{
    switch ($step['op']) {
        case 'batch':
            foreach ((array)($step['sql'][$family] ?? $step['sql']['all']) as $sql) {
                $connection->executeStatement($sql);
            }
            return [];
        case 'insert':
            $affected = $connection->insert($step['table'], values($step['row']), $step['typed'] ?? true ? [] : types($step['row']));
            return ['affected' => $affected, 'lastInsertId' => lastInsertId($connection)];
        case 'bulkInsert':
            return ['affected' => $connection->bulkInsert($step['table'], array_map(values(...), $step['rows']), $step['columns'])];
        case 'update':
            return ['affected' => $connection->update($step['table'], values($step['data']), values($step['where']))];
        case 'delete':
            return ['affected' => $connection->delete($step['table'], values($step['where']))];
        case 'truncate':
            $connection->truncate($step['table']);
            return [];
        case 'select':
            $query = select($connection, $step);
            return ['sql' => $query->getSQL(), 'rows' => rows($query->executeQuery()->fetchAllAssociative())];
        case 'expression':
            $query = $connection->createQueryBuilder();
            return ['sql' => operand($query, $step['expression'])];
        case 'sql':
            $params = values($step['params'] ?? []);
            $types = types($step['params'] ?? []);
            if ($step['statement'] ?? false) {
                return ['affected' => $connection->executeStatement($step['sql'], $params, $types)];
            }
            return ['rows' => rows($connection->executeQuery($step['sql'], $params, $types)->fetchAllAssociative())];
        case 'selectAs':
            // a name as the alias of a column, quoted by the platform
            $sql = 'SELECT 1 AS ' . $connection->quoteIdentifier($step['value']);
            return ['sql' => $sql, 'rows' => rows($connection->executeQuery($sql)->fetchAllAssociative())];
        case 'selectQuoted':
            // a value as a literal in the statement, quoted by the driver
            $sql = 'SELECT ' . $connection->quote(value($step['value'])) . ' AS v';
            return ['sql' => $sql, 'rows' => rows($connection->executeQuery($sql)->fetchAllAssociative())];
        case 'lastInsertId':
            return ['lastInsertId' => lastInsertId($connection)];
        case 'tableInfo':
            $types = [];
            foreach ($connection->getSchemaInformation()->getTableInfo($step['table'])->getColumnInfos() as $name => $column) {
                $types[] = [$name, Type::getTypeRegistry()->lookupName($column->getType())];
            }
            return ['columns' => $types];
        case 'builder':
            $query = $connection->createQueryBuilder();
            $step['type'] === 'update' ? $query->update($step['table']) : $query->delete($step['table']);
            foreach ($step['set'] ?? [] as [$field, $value]) {
                $query->set($field, value($value), true, type($value));
            }
            foreach ($step['setLiteral'] ?? [] as [$field, $value]) {
                $query->set($field, operand($query, $value), false);
            }
            foreach ($step['where'] ?? [] as $node) {
                $query->andWhere(operand($query, $node));
            }
            return ['sql' => $query->getSQL(), 'affected' => $query->executeStatement()];
        case 'quote':
            return ['sql' => $connection->quote(value($step['value']))];
        case 'quoteIdentifier':
            return ['sql' => $connection->quoteIdentifier($step['value'])];
        case 'begin':
            $connection->beginTransaction();
            return [];
        case 'commit':
            $connection->commit();
            return [];
        case 'rollback':
            $connection->rollBack();
            return [];
    }
    throw new \RuntimeException('Unknown operation ' . $step['op']);
}

function dropDatabase(Connection $admin, array $system, string $database): void
{
    if ($system['family'] === 'postgres') {
        // a connection PHP has not closed yet keeps the database
        $admin->executeStatement('SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = ? AND pid <> pg_backend_pid()', [$database]);
    }
    $admin->executeStatement('DROP DATABASE IF EXISTS ' . $database);
}

function error(\Throwable $exception): array
{
    $error = ['class' => (new \ReflectionClass($exception))->getShortName(), 'code' => $exception->getCode()];
    if (getenv('ORACLE_DEBUG')) {
        fwrite(STDERR, $exception->getMessage() . ' ' . $exception->getFile() . ':' . $exception->getLine() . "\n");
    }
    if ($exception instanceof \Doctrine\DBAL\Exception\DriverException) {
        $error['sqlstate'] = $exception->getSQLState();
    }
    return ['error' => $error];
}

$only = array_slice($argv, 1);
$directory = __DIR__ . '/scenarios';
$fixtures = __DIR__ . '/../tests/fixtures/systems';
@mkdir($fixtures, 0777, true);
foreach (glob($directory . '/*.json') as $file) {
    $name = basename($file, '.json');
    if ($only !== [] && !in_array($name, $only, true)) {
        continue;
    }
    if ($name[0] === '_') {
        continue;
    }
    $scenario = json_decode(file_get_contents($file), true, 512, JSON_THROW_ON_ERROR);
    if (isset($scenario['include'])) {
        $included = json_decode(file_get_contents($directory . '/' . $scenario['include'] . '.json'), true, 512, JSON_THROW_ON_ERROR);
        $scenario['steps'] = [...$included['steps'], ...$scenario['steps']];
    }
    $answers = [];
    foreach (SYSTEMS as $systemName => $system) {
        $database = 't3db_oracle_' . $name;
        if ($system['family'] === 'sqlite') {
            $database = sys_get_temp_dir() . '/' . $database . '.sqlite';
            @unlink($database);
        } else {
            $admin = connect($system, $system['family'] === 'postgres' ? 'postgres' : 'mysql');
            dropDatabase($admin, $system, $database);
            $admin->executeStatement('CREATE DATABASE ' . $database . ($system['family'] === 'postgres' ? " ENCODING 'UTF8' TEMPLATE template0" : ' CHARACTER SET utf8mb4'));
            $admin->close();
        }
        $connection = connect($system, $database);
        foreach ($scenario['steps'] as $index => $step) {
            if (isset($step['only']) && !in_array($system['family'], $step['only'], true)) {
                continue;
            }
            schemaInformationIdentifiers();
            try {
                $answer = step($connection, $step, $system['family']);
            } catch (\Throwable $exception) {
                $answer = error($exception);
                if ($step['op'] === 'batch') {
                    throw $exception;
                }
            }
            $answers[$index][json_encode($answer, JSON_THROW_ON_ERROR | JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES)][] = $systemName;
        }
        $connection->close();
        if ($system['family'] !== 'sqlite') {
            $admin = connect($system, $system['family'] === 'postgres' ? 'postgres' : 'mysql');
            dropDatabase($admin, $system, $database);
            $admin->close();
        }
    }
    $recorded = [];
    foreach ($scenario['steps'] as $index => $step) {
        $variants = [];
        foreach ($answers[$index] ?? [] as $answer => $systems) {
            $variants[] = ['systems' => $systems, 'answer' => json_decode($answer, true)];
        }
        $recorded[] = ['step' => $step, 'answers' => $variants];
    }
    file_put_contents(
        $fixtures . '/' . $name . '.json',
        json_encode($recorded, JSON_PRETTY_PRINT | JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES | JSON_THROW_ON_ERROR) . "\n"
    );
    echo $name . ': ' . count($recorded) . " steps\n";
}
