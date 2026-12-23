<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Extbase;

use PHPUnit\Framework\Attributes\DataProvider;
use PHPUnit\Framework\Attributes\Test;
use TYPO3\CMS\Core\Authentication\BackendUserAuthentication;
use TYPO3\CMS\Core\Cache\Event\AddCacheTagEvent;
use TYPO3\CMS\Core\Context\Context;
use TYPO3\CMS\Core\Context\DateTimeAspect;
use TYPO3\CMS\Core\Context\LanguageAspect;
use TYPO3\CMS\Core\Context\UserAspect;
use TYPO3\CMS\Core\Context\WorkspaceAspect;
use TYPO3\CMS\Core\Core\SystemEnvironmentBuilder;
use TYPO3\CMS\Core\Country\Country;
use TYPO3\CMS\Core\Database\Connection;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Domain\DateTimeFactory;
use TYPO3\CMS\Core\EventDispatcher\ListenerProvider;
use TYPO3\CMS\Core\Http\ServerRequest;
use TYPO3\CMS\Core\Schema\FieldTypeFactory;
use TYPO3\CMS\Core\Schema\RelationMap;
use TYPO3\CMS\Core\Schema\TcaSchemaFactory;
use TYPO3\CMS\Core\TypoScript\AST\Node\RootNode;
use TYPO3\CMS\Core\TypoScript\FrontendTypoScript;
use TYPO3\CMS\Core\Utility\ArrayUtility;
use TYPO3\CMS\Extbase\Configuration\ConfigurationManager;
use TYPO3\CMS\Extbase\Configuration\ConfigurationManagerInterface;
use TYPO3\CMS\Extbase\DomainObject\DomainObjectInterface;
use TYPO3\CMS\Extbase\Persistence\ClassesConfiguration;
use TYPO3\CMS\Extbase\Persistence\Generic\LazyLoadingProxy;
use TYPO3\CMS\Extbase\Persistence\Generic\LazyObjectStorage;
use TYPO3\CMS\Extbase\Persistence\Generic\Mapper\ColumnMap;
use TYPO3\CMS\Extbase\Persistence\Generic\Mapper\ColumnMapFactory;
use TYPO3\CMS\Extbase\Persistence\Generic\Mapper\DataMapFactory;
use TYPO3\CMS\Extbase\Persistence\Generic\Mapper\DataMapper;
use TYPO3\CMS\Extbase\Persistence\Generic\PersistenceManager;
use TYPO3\CMS\Extbase\Persistence\Generic\Qom\QueryObjectModelFactory;
use TYPO3\CMS\Extbase\Persistence\Generic\Query;
use TYPO3\CMS\Extbase\Persistence\Generic\Storage\Typo3DbQueryParser;
use TYPO3\CMS\Extbase\Persistence\ObjectStorage;
use TYPO3\CMS\Extbase\Persistence\QueryInterface;
use TYPO3\CMS\Extbase\Persistence\QueryResultInterface;
use TYPO3\CMS\Extbase\Persistence\Repository;
use TYPO3\CMS\Extbase\Tests\Functional\Persistence\Generic\Mapper\ColumnMapFactoryTest;
use TYPO3\CMS\Extbase\Tests\Functional\Persistence\Generic\Mapper\Fixtures\ColumnMapFactoryEntityFixture;
use TYPO3\CMS\Frontend\Authentication\FrontendUserAuthentication;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;
use TYPO3Fluid\Fluid\Core\Variables\StandardVariableProvider;
use TYPO3Fluid\Fluid\View\TemplateView;

/**
 * Records for the Rust port what the persistence layer of Extbase does in the scenarios of
 * persistence.php: the generated SQL, rows, counts and objects of queries, the results of the
 * other steps and the tables changed by persistAll(). It also records the data maps of the
 * fixture models and the column maps of the upstream ColumnMapFactoryTest.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/extbase/oracle/PersistenceOracleTest.php
 */
final class PersistenceOracleTest extends FunctionalTestCase
{
    private const TIME = 1700000000;
    private const EXTENSIONS = 'typo3/sysext/extbase/Tests/Functional/Fixtures/Extensions/';
    private const IGNORED_TABLES = '/^(sqlite_|cache_|be_sessions|fe_sessions|sys_registry$|sys_log$)/';

    protected array $testExtensionsToLoad = [
        self::EXTENSIONS . 'blog_example',
        self::EXTENSIONS . 'parent_child_translation',
        self::EXTENSIONS . 'test_data_mapper',
        self::EXTENSIONS . 'test_startingpoint',
        self::EXTENSIONS . 'test_json_fields',
    ];

    private static array $environment = [];
    private static array $databases = [];
    private static array $recorded = [];

    /** @var array<string, mixed> */
    private array $variables = [];
    private array $snapshot = [];
    /** @var list<string> */
    private array $cacheTags = [];
    /** @var list<string> */
    private array $scopes = [];

    public static function scenarios(): \Generator
    {
        foreach (require __DIR__ . '/persistence.php' as $name => $scenario) {
            yield $name => [$scenario];
        }
    }

    #[DataProvider('scenarios')]
    #[Test]
    public function record(array $scenario): void
    {
        foreach (['EXEC_TIME', 'SIM_EXEC_TIME', 'ACCESS_TIME', 'SIM_ACCESS_TIME'] as $name) {
            $GLOBALS[$name] = str_contains($name, 'ACCESS') ? self::TIME - self::TIME % 60 : self::TIME;
        }
        $features = &$GLOBALS['TYPO3_CONF_VARS']['SYS']['features'];
        $features = ($scenario['features'] ?? []) + ['extbase.enableHistoryTracking' => false, 'extbase.consistentDateTimeHandling' => true, 'frontend.cache.autoTagging' => false];
        if (self::$environment === []) {
            self::$environment = $this->environment();
        }
        foreach ($scenario['tca'] ?? [] as [$path, $value]) {
            $GLOBALS['TCA'] = ArrayUtility::setValueByPath($GLOBALS['TCA'], $path, $value);
        }
        if (isset($scenario['tca'])) {
            $this->get('cache.extbase')->flush();
            $this->get(TcaSchemaFactory::class)->rebuild($GLOBALS['TCA']);
        }
        foreach ($scenario['data'] as $file) {
            $this->importCSVDataSet(ORIGINAL_ROOT . 'typo3/sysext/extbase/Tests/Functional/Persistence/' . $file);
        }
        // Imported posts without a date get the current time.
        $this->connection()->executeStatement('UPDATE tx_blogexample_domain_model_post SET date = ' . self::TIME . ' WHERE date > ' . self::TIME);
        foreach ($scenario['rows'] ?? [] as [$table, $row]) {
            $this->connection()->insert($table, $row);
        }
        $context = $this->get(Context::class);
        $context->setAspect('date', new DateTimeAspect(DateTimeFactory::createFromTimestamp(self::TIME)));
        [$userType, $userId] = $scenario['user'] ?? ['', 0];
        if ($userType === 'backend') {
            $user = new BackendUserAuthentication();
            $user->user = ['uid' => $userId];
            $context->setAspect('backend.user', new UserAspect($user));
        }
        $user = new FrontendUserAuthentication();
        $user->user = $userType === 'frontend' ? ['uid' => $userId] : null;
        $context->setAspect('frontend.user', new UserAspect($user, $scenario['groups'] ?? [0, -1]));
        $context->setAspect('workspace', new WorkspaceAspect($scenario['workspace'] ?? 0));
        $language = $scenario['language'] ?? [0, 0, LanguageAspect::OVERLAYS_ON_WITH_FLOATING, []];
        $context->setAspect('language', new LanguageAspect(...$language));

        if ($scenario['application'] === 'backend') {
            // FAL checks the permissions of the backend user.
            $GLOBALS['BE_USER'] = new BackendUserAuthentication();
            $GLOBALS['BE_USER']->user = ['uid' => 1, 'admin' => 1];
        }
        $request = (new ServerRequest())->withAttribute('applicationType', $scenario['application'] === 'backend' ? SystemEnvironmentBuilder::REQUESTTYPE_BE : SystemEnvironmentBuilder::REQUESTTYPE_FE);
        if ($scenario['application'] === 'frontend') {
            $typoScript = new FrontendTypoScript(new RootNode(), [], [], []);
            $typoScript->setSetupArray([]);
            $request = $request->withAttribute('frontend.typoscript', $typoScript);
        }
        $GLOBALS['TYPO3_REQUEST'] = $request;
        $configurationManager = $this->get(ConfigurationManager::class);
        $configurationManager->setConfiguration($scenario['configuration'] ?? ['extensionName' => 'blog_example', 'pluginName' => 'test']);
        $configurationManager->setRequest($request);
        $configuration = $configurationManager->getConfiguration(ConfigurationManagerInterface::CONFIGURATION_TYPE_FRAMEWORK);

        $this->snapshot = $this->snapshot();
        $database = array_filter($this->snapshot, static fn(array $table): bool => $table['rows'] !== []);
        $hash = md5(json_encode($database, JSON_THROW_ON_ERROR));
        self::$databases[$hash] = $database;
        $this->getContainer()->set('extbase-oracle.cache-tags', function (AddCacheTagEvent $event): void {
            $this->cacheTags[] = $event->cacheTag->name;
        });
        $this->get(ListenerProvider::class)->addListener(AddCacheTagEvent::class, 'extbase-oracle.cache-tags');
        $steps = [];
        foreach ($scenario['steps'] as $step) {
            $this->cacheTags = [];
            $steps[] = ['step' => $step] + $this->attempt(fn(): mixed => $this->step($step)) + ['cacheTags' => $this->cacheTags];
        }
        self::$recorded[(string)$this->dataName()] = [
            'application' => $scenario['application'],
            'features' => $features,
            'user' => [$userType, $userId],
            'groups' => $scenario['groups'] ?? [0, -1],
            'workspace' => $scenario['workspace'] ?? 0,
            'language' => $language,
            'tca' => $scenario['tca'] ?? [],
            'persistence' => $configuration['persistence'] ?? [],
            'database' => $hash,
            'steps' => $steps,
        ];
        if (isset($scenario['tca'])) {
            $this->get('cache.extbase')->flush();
        }
        self::assertTrue(true);
    }

    public static function tearDownAfterClass(): void
    {
        parent::tearDownAfterClass();
        $flags = JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRESERVE_ZERO_FRACTION | JSON_THROW_ON_ERROR;
        $lines = static fn(array $entries): string => implode(",\n", array_map(
            static fn(string|int $key, mixed $value): string => json_encode((string)$key, $flags) . ': ' . json_encode($value, $flags),
            array_keys($entries),
            $entries
        ));
        $scenarios = [];
        foreach (self::$recorded as $name => $scenario) {
            $steps = array_map(static fn(array $step): string => json_encode($step, $flags), $scenario['steps']);
            unset($scenario['steps']);
            $scenarios[] = json_encode($name, $flags) . ': ' . substr(json_encode($scenario, $flags), 0, -1) . ', "steps": [' . "\n" . implode(",\n", $steps) . "\n]}";
        }
        file_put_contents(
            __DIR__ . '/../tests/fixtures/persistence.json',
            "{\n" . $lines(self::$environment) . ",\n\"databases\": {\n" . $lines(self::$databases) . "\n},\n\"scenarios\": {\n" . implode(",\n", $scenarios) . "\n}}\n"
        );
    }

    private function connection(): Connection
    {
        return $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
    }

    private function environment(): array
    {
        $tables = array_values(array_filter(
            array_keys($GLOBALS['TCA']),
            static fn(string $table): bool => str_starts_with($table, 'tx_')
                || in_array($table, ['pages', 'tt_content', 'fe_users', 'fe_groups', 'sys_category', 'sys_file', 'sys_file_reference', 'sys_file_storage', 'sys_file_metadata'], true)
        ));
        $tca = array_intersect_key($GLOBALS['TCA'], array_flip($tables));
        foreach ($tca as &$table) {
            foreach ($table['columns'] as &$column) {
                $column = ['config' => $column['config'] ?? []] + array_intersect_key($column, ['l10n_mode' => 1]);
                if ($column['config']['type'] === 'datetime') {
                    // The default may be time().
                    unset($column['config']['default']);
                }
                unset($column['config']['fieldWizard'], $column['config']['fieldControl'], $column['config']['appearance'], $column['config']['overrideChildTca'], $column['config']['valuePicker']);
            }
            $table['types'] = array_map(static fn(): array => ['showitem' => ''], $table['types'] ?? []);
            unset($table['palettes']);
        }
        unset($table, $column);
        $schema = array_filter(
            $this->connection()->executeQuery('SELECT tbl_name, sql FROM sqlite_master WHERE sql IS NOT NULL ORDER BY rowid')->fetchAllAssociative(),
            static fn(array $entry): bool => preg_match(self::IGNORED_TABLES, $entry['tbl_name']) === 0
        );
        $dataMaps = [];
        $classes = $this->get(ClassesConfiguration::class)->getConfiguration();
        foreach (array_merge(...array_map(static fn(string $extension): array => glob(ORIGINAL_ROOT . $extension . '/Classes/Domain/Model/*.php'), $this->testExtensionsToLoad)) as $file) {
            preg_match('/^namespace (.*);/m', (string)file_get_contents($file), $matches);
            $class = $matches[1] . '\\' . basename($file, '.php');
            if (is_subclass_of($class, DomainObjectInterface::class)) {
                $dataMaps[] = $class;
            }
        }
        $dataMaps = [...$dataMaps, ...array_keys(array_filter($classes, static fn(string $class): bool => str_starts_with($class, 'TYPO3\\CMS\\Extbase\\Domain\\Model\\'), ARRAY_FILTER_USE_KEY))];
        $columnMaps = [];
        foreach ((new \ReflectionClass(ColumnMapFactoryTest::class))->getMethods(\ReflectionMethod::IS_STATIC | \ReflectionMethod::IS_PUBLIC) as $method) {
            if (!$method->isStatic() || !$method->isPublic() || !str_ends_with($method->getName(), 'DataProvider') || $method->getDeclaringClass()->getName() !== ColumnMapFactoryTest::class) {
                continue;
            }
            foreach ($method->invoke(null) as $name => $arguments) {
                $arguments = array_values($arguments);
                if (!is_string($arguments[0] ?? null) || !is_array($arguments[1] ?? null) || !is_string($arguments[2] ?? null)) {
                    continue;
                }
                [$columnName, $columnConfiguration, $propertyName] = $arguments;
                $columnMaps[$method->getName() . ' ' . $name] = [
                    'column' => $columnName,
                    'configuration' => $columnConfiguration,
                    'property' => $propertyName,
                ] + $this->attempt(fn(): array => $this->dumpColumnMap($this->get(ColumnMapFactory::class)->create(
                    $this->get(FieldTypeFactory::class)->createFieldType($columnName, $columnConfiguration, 'virtual', new RelationMap()),
                    $propertyName,
                    ColumnMapFactoryEntityFixture::class
                )));
            }
        }
        return [
            'time' => self::TIME,
            'timezone' => date_default_timezone_get(),
            'schema' => array_column($schema, 'sql'),
            'tca' => $tca,
            'classes' => $classes,
            'dataMaps' => array_combine($dataMaps, array_map($this->dumpDataMap(...), $dataMaps)),
            'columnMaps' => $columnMaps,
        ];
    }

    private function dumpColumnMap(ColumnMap $columnMap): array
    {
        return ['type' => $columnMap->type->value, 'typeOfRelation' => $columnMap->typeOfRelation->name] + get_object_vars($columnMap);
    }

    private function dumpDataMap(string $class): array
    {
        $dataMap = get_object_vars($this->get(DataMapFactory::class)->buildDataMap($class));
        $dataMap['columnMaps'] = array_map($this->dumpColumnMap(...), $dataMap['columnMaps']);
        return $dataMap;
    }

    /** All rows by table, with the random scopes of the history numbered. */
    private function snapshot(): array
    {
        $connection = $this->connection();
        $snapshot = [];
        foreach ($connection->executeQuery('SELECT name FROM sqlite_master WHERE type = \'table\' ORDER BY name')->fetchFirstColumn() as $table) {
            if (preg_match(self::IGNORED_TABLES, $table) === 1) {
                continue;
            }
            $rows = $connection->executeQuery('SELECT * FROM ' . $connection->quoteIdentifier($table) . ' ORDER BY rowid')->fetchAllAssociative();
            foreach ($rows as &$row) {
                if ($table === 'sys_history' && preg_match('/^0400\$(.{32}):([0-9a-f]{32})$/', (string)$row['correlation_id'], $matches) === 1) {
                    if (!in_array($matches[1], $this->scopes, true)) {
                        $this->scopes[] = $matches[1];
                    }
                    $row['correlation_id'] = '0400$' . array_search($matches[1], $this->scopes, true) . ':' . $matches[2];
                }
            }
            unset($row);
            $snapshot[$table] = ['columns' => array_keys($rows[0] ?? []), 'rows' => array_map(array_values(...), $rows)];
        }
        return $snapshot;
    }

    private function attempt(callable $callback): array
    {
        try {
            return ['result' => $callback()];
        } catch (\Throwable $e) {
            $message = preg_replace(['/, called in .*$/', '/ in \S+ on line \d+/'], '', $e->getMessage());
            return ['exception' => [$e::class, $e->getCode(), $message]];
        }
    }

    private function argument(mixed $argument): mixed
    {
        if (!is_array($argument)) {
            return $argument;
        }
        return match (array_key_first($argument)) {
            'ref' => $this->variables[$argument['ref']],
            'date', 'value' => new $argument['class'](reset($argument)),
            'enum' => constant($argument['enum']),
            default => array_map($this->argument(...), $argument),
        };
    }

    private function repository(?string $class): Repository|PersistenceManager
    {
        return $this->get($class ?? PersistenceManager::class);
    }

    private function step(array $step): mixed
    {
        $operation = array_shift($step);
        $persistenceManager = $this->get(PersistenceManager::class);
        switch ($operation) {
            case 'new':
                $this->variables[$step[0]] = new $step[1](...array_map($this->argument(...), $step[2] ?? []));
                return null;
            case 'clone':
                $this->variables[$step[0]] = clone $this->variables[$step[1]];
                return null;
            case 'item':
                [$name, $storage, $index] = $step;
                return $this->store($name, $this->variables[$storage]->toArray()[$index]);
            case 'call':
                [$name, $method] = $step;
                $result = $this->variables[$name]->{$method}(...array_map($this->argument(...), $step[2] ?? []));
                return isset($step[3]) ? $this->store($step[3], $result) : $this->dump($result);
            case 'count':
                return count($this->variables[$step[0]]);
            case 'iterate':
                return array_map($this->dump(...), iterator_to_array($this->variables[$step[0]], false));
            case 'path':
                return $this->dump((new StandardVariableProvider($this->variables))->getByPath($step[0]));
            case 'render':
                $view = new TemplateView();
                $view->getRenderingContext()->getTemplatePaths()->setTemplateSource($step[0]);
                $view->assignMultiple($this->variables);
                return $view->render();
            case 'dump':
                $object = $this->variables[$step[0]];
                return $object === null ? null : $this->dumpObject($object, $step[1]);
            case 'find':
                return $this->store($step[0], $this->repository($step[1])->findByUid($step[2]));
            case 'findAll':
                return $this->store($step[0], $this->repository($step[1])->findAll());
            case 'findBy':
                [$name, $class, $criteria] = $step;
                $result = $this->repository($class)->findBy($criteria, $step[3] ?? null, $step[4] ?? null, $step[5] ?? null);
                $this->variables[$name] = $result;
                return $this->objects($result, 0);
            case 'findOneBy':
                return $this->store($step[0], $this->repository($step[1])->findOneBy($step[2], $step[3] ?? null));
            case 'countBy':
                return $this->repository($step[0])->count($step[1]);
            case 'byIdentifier':
                return $this->store($step[0], $persistenceManager->getObjectByIdentifier($this->argument($step[2]), $step[1]));
            case 'identifier':
                $identifier = $persistenceManager->getIdentifierByObject($this->variables[$step[0]]);
                return isset($step[1]) ? $this->store($step[1], $identifier) : $identifier;
            case 'isNew':
                return $persistenceManager->isNewObject($this->variables[$step[0]]);
            case 'add':
            case 'update':
            case 'remove':
                $this->repository($step[1] ?? null)->{$operation}($this->variables[$step[0]]);
                return null;
            case 'persist':
                try {
                    $persistenceManager->persistAll();
                } finally {
                    $before = $this->snapshot;
                    $this->snapshot = $this->snapshot();
                }
                return array_filter($this->snapshot, static fn(array $rows, string $table): bool => $rows !== $before[$table], ARRAY_FILTER_USE_BOTH);
            case 'clear':
                $persistenceManager->clearState();
                return null;
            case 'language':
                $this->get(Context::class)->setAspect('language', new LanguageAspect(...$step));
                return null;
            case 'map':
                return $this->store($step[0], $this->get(DataMapper::class)->map($step[1], $step[2])[0]);
            case 'plain':
                $columnMap = isset($step[1]) ? $this->get(DataMapFactory::class)->buildDataMap($step[1])->getColumnMap($step[2]) : null;
                return $this->get(DataMapper::class)->getPlainValue($this->argument($step[0]), $columnMap);
            case 'result':
                return $this->store($step[0], $this->query($step[1], $step[2])->execute());
            case 'query':
                $spec = $step[1];
                $query = $this->query($step[0], $spec);
                $sql = isset($spec['statement']) ? [] : ['sql' => $this->attempt(function () use ($query): array {
                    $queryBuilder = $this->get(Typo3DbQueryParser::class)->convertQueryToDoctrineQueryBuilder($query);
                    return [$queryBuilder->getSQL(), $queryBuilder->getParameters()];
                })];
                return $sql + [
                    'rows' => $this->attempt(static fn(): array => array_map(
                        static fn(array $row): array => [$row['uid'], $row['_LOCALIZED_UID'] ?? null, md5(json_encode(array_filter($row, static fn(mixed $value): bool => !is_object($value)), JSON_THROW_ON_ERROR))],
                        $query->execute(true)
                    )),
                    'count' => $this->attempt(static fn(): int => $query->execute()->count()),
                    'first' => $this->attempt(fn(): mixed => $this->dump($query->execute()->getFirst())),
                    'objects' => $this->attempt(fn(): array => $this->objects($query->execute(), $spec['dump'] ?? 0)),
                ];
        }
        throw new \LogicException('Unknown step ' . $operation, 1734900001);
    }

    private function store(string $name, mixed $value): mixed
    {
        unset($this->variables[$name]);
        $dump = $this->dump($value);
        $this->variables[$name] = $value;
        return $dump;
    }

    private function query(string $class, array $spec): QueryInterface
    {
        $query = is_subclass_of($class, Repository::class)
            ? $this->get($class)->createQuery()
            : $this->get(PersistenceManager::class)->createQueryForType($class);
        foreach ($spec['settings'] ?? [] as $name => $value) {
            if ($name === 'language') {
                $query->getQuerySettings()->setLanguageAspect(new LanguageAspect(...$value));
                continue;
            }
            $query->getQuerySettings()->{'set' . ucfirst($name)}($value);
        }
        if (isset($spec['join'])) {
            [$relationTable, $childKey, $childClass, $childTable] = $spec['join'];
            $factory = $this->get(QueryObjectModelFactory::class);
            $query->setSource($factory->join(
                $factory->selector(null, $relationTable),
                $factory->selector($childClass, $childTable),
                Query::JCR_JOIN_TYPE_INNER,
                $factory->equiJoinCondition($relationTable, $childKey, $childTable, 'uid')
            ));
        }
        if (isset($spec['orderings'])) {
            if (array_filter($spec['orderings'], static fn(array $ordering): bool => is_array($ordering[0])) === []) {
                $query->setOrderings(array_column($spec['orderings'], 1, 0));
            } else {
                $query->setOrderings([]);
                foreach ($spec['orderings'] as [$operand, $direction]) {
                    $query->addOrderBy($this->operand($query, $operand), $direction);
                }
            }
        }
        if (isset($spec['matching'])) {
            $query->matching($this->constraint($query, $spec['matching']));
        }
        if (isset($spec['statement'])) {
            $query->statement(...$spec['statement']);
        }
        if (isset($spec['limit'])) {
            $query->setLimit($spec['limit']);
        }
        if (isset($spec['offset'])) {
            $query->setOffset($spec['offset']);
        }
        return $query;
    }

    private function operand(QueryInterface $query, string|array $operand): mixed
    {
        if (is_string($operand)) {
            return $operand;
        }
        $function = array_shift($operand);
        return $query->{$function}(...array_map(fn(string|array $item): mixed => $this->operand($query, $item), $operand));
    }

    private function constraint(QueryInterface $query, array $constraint): mixed
    {
        $operator = array_shift($constraint);
        if (in_array($operator, ['and', 'or', 'not'], true)) {
            return $query->{'logical' . ucfirst($operator)}(...array_map(fn(array $item): mixed => $this->constraint($query, $item), $constraint));
        }
        return $query->{$operator}(...array_map($this->argument(...), $constraint));
    }

    private function objects(QueryResultInterface $result, int $depth): array
    {
        return array_map(
            fn(object $object): mixed => $depth === 0 ? $this->dump($object) : $this->dumpObject($object, $depth),
            $result->toArray()
        );
    }

    /** A value as JSON; objects held by a variable appear by its name. */
    private function dump(mixed $value): mixed
    {
        if (is_float($value)) {
            return ['float' => (string)$value];
        }
        if (is_array($value)) {
            return ['array' => array_map(fn(int|string $key, mixed $item): array => [$key, $this->dump($item)], array_keys($value), $value)];
        }
        if (!is_object($value)) {
            return $value;
        }
        $name = array_search($value, $this->variables, true);
        if ($name !== false) {
            return ['is' => $name];
        }
        if ($value instanceof \UnitEnum) {
            return ['enum' => $value::class . '::' . $value->name];
        }
        if ($value instanceof \DateTimeInterface) {
            return ['class' => $value::class, 'date' => $value->format('Y-m-d\TH:i:sP')];
        }
        if ($value instanceof Country) {
            return ['country' => [$value->getAlpha2IsoCode(), $value->getName(), $value->getOfficialName()]];
        }
        if ($value instanceof LazyLoadingProxy) {
            return ['proxy' => $value->_getTypeAndUidString()];
        }
        if ($value instanceof LazyObjectStorage && !$value->isInitialized()) {
            return ['lazy' => $value::class];
        }
        if ($value instanceof ObjectStorage) {
            $items = [];
            foreach ($value as $item) {
                $items[] = $this->dump($item);
            }
            return ['class' => $value::class, 'dirty' => $value->_isDirty(), 'items' => $items];
        }
        if ($value instanceof DomainObjectInterface) {
            return ['class' => $value::class, 'uid' => $value->getUid(), 'localized' => $value->_getProperty('_localizedUid')];
        }
        return ['class' => $value::class] + ($value instanceof \Stringable ? ['string' => (string)$value] : []);
    }

    /** All properties of a domain object; relations are loaded up to the given depth. */
    private function dumpObject(DomainObjectInterface $object, int $depth): array
    {
        $properties = $object->_getProperties();
        foreach ($properties as $name => $value) {
            if ($depth > 1 && $value instanceof LazyLoadingProxy) {
                $value = $value->_loadRealInstance();
            }
            $properties[$name] = match (true) {
                $depth > 1 && $value instanceof DomainObjectInterface => $this->dumpObject($value, $depth - 1),
                $depth > 1 && $value instanceof ObjectStorage => array_map(fn(DomainObjectInterface $item): array => $this->dumpObject($item, $depth - 1), $value->toArray()),
                default => $this->dump($value),
            };
        }
        foreach (['_localizedUid', '_languageUid', '_versionedUid'] as $name) {
            $properties[$name] = $object->_getProperty($name);
        }
        return ['class' => $object::class, 'properties' => $properties];
    }
}
