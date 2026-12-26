<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\DataHandler;

use Doctrine\DBAL\Types\Type;
use PHPUnit\Framework\AssertionFailedError;
use PHPUnit\Framework\Attributes\DataProvider;
use PHPUnit\Framework\Attributes\DataProviderExternal;
use PHPUnit\Framework\Attributes\Group;
use PHPUnit\Framework\Attributes\Test;
use PHPUnit\Framework\SkippedTest;
use PHPUnit\Framework\TestCase;
use TYPO3\CMS\Backend\Utility\BackendUtility;
use TYPO3\CMS\Core\Authentication\BackendUserAuthentication;
use TYPO3\CMS\Core\Cache\CacheManager;
use TYPO3\CMS\Core\Context\Context;
use TYPO3\CMS\Core\Context\DateTimeAspect;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\DataHandling\DataHandler;
use TYPO3\CMS\Core\EventDispatcher\ListenerProvider;
use TYPO3\CMS\Core\Localization\LanguageServiceFactory;
use TYPO3\CMS\Core\Schema\TcaSchemaFactory;
use TYPO3\CMS\Core\Site\SiteFinder;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\CMS\Frontend\Event\BeforePageIsResolvedEvent;

require_once __DIR__ . '/../../schema/oracle/StoredSchema.php';
require_once __DIR__ . '/Scenarios/SuggestedUidTest.php';

/**
 * Records what the DataHandler does in the upstream functional test scenarios, for the Rust port.
 *
 * The upstream test classes are final, so this test drives them itself: it creates each test
 * case, runs setUp(), the test method and tearDown(), and records every DataHandler run the
 * test method starts. A run is the top-level instance's start() with process_datamap() and/or
 * process_cmdmap(); instances the DataHandler creates itself are part of the run. For each run
 * it records the input (data map, command map, flags, backend user, TCA, page TSconfig, sites,
 * labels, the full database before) and the result (the full database after, substNEWwithIDs,
 * copy mappings, errorLog, exceptions).
 *
 * The database after a run is the state when the next run starts or the test method ends, which
 * includes the reference index update and cache clearing the outermost instance does last.
 * EXEC_TIME is fixed to 2000000000 from the first run on.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/datahandler/oracle/DataHandlerOracleTest.php
 */
final class DataHandlerOracleTest extends TestCase
{
    /**
     * In the future of the clock, so that backend user sessions created by the test stay valid.
     */
    public const EXEC_TIME = 2000000000;
    private const FUNCTIONAL = 'TYPO3\\CMS\\Core\\Tests\\Functional\\';

    /**
     * Upstream test classes by scenario group, relative to the namespace of the core functional tests.
     */
    private const GROUPS = [
        'Regular/Modify' => 'DataScenarios\\Regular\\Modify\\ActionTest',
        'RegularFreeMode/Modify' => 'DataScenarios\\RegularFreeMode\\Modify\\ActionTest',
        'RegularLocalize/Modify' => 'DataScenarios\\RegularLocalize\\Modify\\ActionTest',
        'IrreForeignField/Modify' => 'DataScenarios\\IrreForeignField\\Modify\\ActionTest',
        'IrreForeignField/InlineLocalizeSynchronize' => 'DataScenarios\\IrreForeignField\\InlineLocalizeSynchronize\\ActionTest',
        'IrreCsv/Modify' => 'DataScenarios\\IrreCsv\\Modify\\ActionTest',
        'ManyToMany/Modify' => 'DataScenarios\\ManyToMany\\Modify\\ActionTest',
        'Group/Modify' => 'DataScenarios\\Group\\Modify\\ActionTest',
        'Select/Modify' => 'DataScenarios\\Select\\Modify\\ActionTest',
        'SelectFlex/Modify' => 'DataScenarios\\SelectFlex\\Modify\\ActionTest',
        'Flex/Modify' => 'DataScenarios\\Flex\\Modify\\ActionTest',
        'FlexSectionContainer/Modify' => 'DataScenarios\\FlexSectionContainer\\Modify\\ActionTest',
        'CategoryManyToMany/Modify' => 'DataScenarios\\CategoryManyToMany\\Modify\\ActionTest',
        'CategoryOneToMany/Modify' => 'DataScenarios\\CategoryOneToMany\\Modify\\ActionTest',
        'CategoryOneToOne/Modify' => 'DataScenarios\\CategoryOneToOne\\Modify\\ActionTest',
        'FAL/Modify' => 'DataScenarios\\FAL\\Modify\\ActionTest',
        'UniqueValue/Modify' => 'DataScenarios\\UniqueValue\\Modify\\ActionTest',
        'Uuid/Modify' => 'DataScenarios\\Uuid\\Modify\\ActionTest',
        'DataHandler/AlwaysAllowLiveEditWorkspace' => 'DataHandling\\DataHandler\\AlwaysAllowLiveEditWorkspaceTest',
        'DataHandler/CheckboxValidation' => 'DataHandling\\DataHandler\\CheckboxValidationTest',
        'DataHandler/ClearCacheQueue' => 'DataHandling\\DataHandler\\ClearCacheQueueTest',
        'DataHandler/CopyPageWithBidirectionalMM' => 'DataHandling\\DataHandler\\CopyPageWithBidirectionalMMTest',
        'DataHandler/CopyRecord' => 'DataHandling\\DataHandler\\CopyRecordTest',
        'DataHandler/CorrelationId' => 'DataHandling\\DataHandler\\CorrelationIdTest',
        'DataHandler/DatetimeLegacy' => 'DataHandling\\DataHandler\\DatetimeLegacyTest',
        'DataHandler/Datetime' => 'DataHandling\\DataHandler\\DatetimeTest',
        'DataHandler/DefaultValues' => 'DataHandling\\DataHandler\\DefaultValuesTest',
        'DataHandler/DeleteAction' => 'DataHandling\\DataHandler\\DeleteActionTest',
        'DataHandler/DeletePage' => 'DataHandling\\DataHandler\\DeletePageTest',
        'DataHandler/ExcludeColumns' => 'DataHandling\\DataHandler\\ExcludeColumnsTest',
        'DataHandler/FileReferenceHiddenField' => 'DataHandling\\DataHandler\\FileReferenceHiddenFieldTest',
        'DataHandler/Hook' => 'DataHandling\\DataHandler\\HookTest',
        'DataHandler/InlineChildLanguage' => 'DataHandling\\DataHandler\\InlineChildLanguageTest',
        'DataHandler/IntegerColumnSanitization' => 'DataHandling\\DataHandler\\IntegerColumnSanitizationTest',
        'DataHandler/ItemsProcessorFailure' => 'DataHandling\\DataHandler\\ItemsProcessorFailureTest',
        'DataHandler/LocalizeRecordAccess' => 'DataHandling\\DataHandler\\LocalizeRecordAccessTest',
        'DataHandler/LocalizeRecord' => 'DataHandling\\DataHandler\\LocalizeRecordTest',
        'DataHandler/MonoglotInlineChildCopyOrigin' => 'DataHandling\\DataHandler\\MonoglotInlineChildCopyOriginTest',
        'DataHandler/MonoglotInlineChildRemovedFromDefaultRecord' => 'DataHandling\\DataHandler\\MonoglotInlineChildRemovedFromDefaultRecordTest',
        'DataHandler/MoveAction' => 'DataHandling\\DataHandler\\MoveActionTest',
        'DataHandler/MoveUniqueFieldsHistory' => 'DataHandling\\DataHandler\\MoveUniqueFieldsHistoryTest',
        'DataHandler/NewRecordOutsideSite' => 'DataHandling\\DataHandler\\NewRecordOutsideSiteTest',
        'DataHandler/NewRecordWithoutResolvablePid' => 'DataHandling\\DataHandler\\NewRecordWithoutResolvablePidTest',
        'DataHandler/NewTranslationOfNewRecord' => 'DataHandling\\DataHandler\\NewTranslationOfNewRecordTest',
        'DataHandler/PagePermission' => 'DataHandling\\DataHandler\\PagePermissionTest',
        'DataHandler/PageTranslationFeGroup' => 'DataHandling\\DataHandler\\PageTranslationFeGroupTest',
        'DataHandler/Security' => 'DataHandling\\DataHandler\\SecurityTest',
        'DataHandler/SelectCheckBox' => 'DataHandling\\DataHandler\\SelectCheckBoxTest',
        'DataHandler/SlugUnique' => 'DataHandling\\DataHandler\\SlugUniqueTest',
        'DataHandler/SwitchDoktype' => 'DataHandling\\DataHandler\\SwitchDoktypeTest',
        'DataHandler/TranslationDiffSourceLanguageFields' => 'DataHandling\\DataHandler\\TranslationDiffSourceLanguageFieldsTest',
        'DataHandler/TranslationDiffSource' => 'DataHandling\\DataHandler\\TranslationDiffSourceTest',
        'DataHandler/TranslationSwitchedToDefaultLanguage' => 'DataHandling\\DataHandler\\TranslationSwitchedToDefaultLanguageTest',
        'DataHandler/UndeleteRecord' => 'DataHandling\\DataHandler\\UndeleteRecordTest',
        'Regular/CheckValue' => 'DataHandling\\Regular\\CheckValueTest',
        'Regular/CheckValueForCheckboxes' => 'DataHandling\\Regular\\CheckValueTestForCheckboxesTest',
        'Regular/CheckValueForSelect' => 'DataHandling\\Regular\\CheckValueTestForSelectTest',
        'Regular/MinValue' => 'DataHandling\\Regular\\MinValueTest',
        'Regular/PagesTsConfigGuard' => 'DataHandling\\Regular\\Hooks\\PagesTsConfigGuardTest',
        'Regular/MultiSite' => 'DataHandling\\Regular\\MultiSite\\MultiSiteTest',
        'Flexform/Action' => 'DataHandling\\Flexform\\ActionTest',
        'FlexformIrre/Action' => 'DataHandling\\FlexformIrre\\ActionTest',
        'Localization/SynchronizedTranslationField' => 'DataHandling\\Localization\\SynchronizedTranslationFieldTest',
        'ColumnsOverrides' => 'DataHandling\\ColumnsOverridesTest',
        'TypeSpecificTcaDefaults' => 'DataHandling\\TypeSpecificTcaDefaultsIntegrationTest',
        // Scenarios of this port, for what no upstream test does; their classes are named in full.
        'Oracle/SuggestedUid' => '\\' . Scenarios\SuggestedUidTest::class,
    ];

    /** @var array<string, list<array>> */
    private static array $tests = [];

    /**
     * The groups of upstream tests that do not run on the system of this recording.
     */
    private static function excludedGroups(): array
    {
        return match (getenv('typo3DatabaseDriver') ?: 'pdo_sqlite') {
            'pdo_sqlite' => ['not-sqlite', 'not-pdo_sqlite'],
            'pdo_pgsql' => ['not-postgres', 'not-pdo_pgsql'],
            default => ['not-mysql', 'not-mariadb', 'not-' . getenv('typo3DatabaseDriver')],
        };
    }

    public static function scenarios(): \Generator
    {
        $only = getenv('RUST_ORACLE_GROUPS') ?: '';
        $selected = $only === '' ? null : array_map('trim', explode(',', $only));
        foreach (self::GROUPS as $group => $relativeClass) {
            if ($selected !== null && !in_array($group, $selected, true)) {
                continue;
            }
            $class = str_starts_with($relativeClass, '\\') ? $relativeClass : self::FUNCTIONAL . $relativeClass;
            $reflection = new \ReflectionClass($class);
            foreach ($reflection->getMethods(\ReflectionMethod::IS_PUBLIC) as $method) {
                if ($method->getAttributes(Test::class) === []) {
                    continue;
                }
                $excluded = false;
                foreach ($method->getAttributes(Group::class) as $groupAttribute) {
                    if (in_array($groupAttribute->getArguments()[0] ?? '', self::excludedGroups(), true)) {
                        $excluded = true;
                    }
                }
                if ($excluded) {
                    continue;
                }
                $dataSets = self::dataSets($reflection, $method);
                if ($dataSets === null) {
                    yield $group . '::' . $method->getName() => [$group, $class, $method->getName(), [], ''];
                    continue;
                }
                foreach ($dataSets as $dataName => $arguments) {
                    yield $group . '::' . $method->getName() . ' with ' . $dataName => [$group, $class, $method->getName(), array_values($arguments), (string)$dataName];
                }
            }
        }
    }

    private static function dataSets(\ReflectionClass $class, \ReflectionMethod $method): ?array
    {
        $dataSets = null;
        foreach ($method->getAttributes(DataProvider::class) as $attribute) {
            $provider = $class->getMethod($attribute->getArguments()[0]);
            $dataSets = array_merge($dataSets ?? [], iterator_to_array($provider->invoke(null)));
        }
        foreach ($method->getAttributes(DataProviderExternal::class) as $attribute) {
            [$providerClass, $providerMethod] = $attribute->getArguments();
            $dataSets = array_merge($dataSets ?? [], iterator_to_array((new \ReflectionMethod($providerClass, $providerMethod))->invoke(null)));
        }
        return $dataSets;
    }

    #[DataProvider('scenarios')]
    #[Test]
    public function record(string $group, string $class, string $method, array $arguments, string $dataName): void
    {
        $test = new $class($method);
        $entry = ['name' => $method . ($dataName !== '' ? ' with ' . $dataName : '')];
        try {
            (new \ReflectionMethod($test, 'setUp'))->invoke($test);
        } catch (SkippedTest $e) {
            $entry['outcome'] = 'skipped: ' . $e->getMessage();
            self::$tests[$group][] = $entry;
            self::assertTrue(true);
            return;
        }
        Recorder::begin();
        try {
            $test->$method(...$arguments);
            $entry['outcome'] = 'passed';
        } catch (SkippedTest $e) {
            $entry['outcome'] = 'skipped: ' . $e->getMessage();
        } catch (AssertionFailedError $e) {
            $entry['outcome'] = 'failed: ' . substr($e->getMessage(), 0, 2000);
        } catch (\Throwable $e) {
            $entry['outcome'] = 'exception';
            $entry['exception'] = ['class' => get_class($e), 'code' => $e->getCode(), 'message' => $e->getMessage()];
            Recorder::exception($e);
        }
        $entry['runs'] = Recorder::end();
        if (Recorder::$notes !== []) {
            $entry['notes'] = array_slice(array_values(array_unique(Recorder::$notes)), 0, 20);
        }
        try {
            (new \ReflectionMethod($test, 'tearDown'))->invoke($test);
        } catch (\Throwable $e) {
            $entry['tearDown'] = substr($e->getMessage(), 0, 2000);
        }
        self::$tests[$group][] = $entry;
        self::assertTrue(true);
    }

    public static function tearDownAfterClass(): void
    {
        parent::tearDownAfterClass();
        $directory = __DIR__ . '/../tests/fixtures';
        @mkdir($directory . '/shared', 0777, true);
        foreach (Recorder::$shared as $hash => $data) {
            file_put_contents($directory . '/shared/' . $hash . '.json', Recorder::json($data) . "\n");
        }
        foreach (self::$tests as $group => $tests) {
            $lines = array_map(static fn(array $test): string => Recorder::json($test), $tests);
            file_put_contents(
                $directory . '/' . str_replace('/', '-', $group) . '.json',
                '{"group": ' . Recorder::json($group) . ', "execTime": ' . self::EXEC_TIME . ', "tests": [' . "\n" . implode(",\n", $lines) . "\n]}\n"
            );
        }
    }
}

/**
 * Collects the DataHandler runs of one upstream test.
 */
final class Recorder
{
    /** @var array<string, mixed> TCA, schema and column types by hash, written once */
    public static array $shared = [];

    private static bool $recording = false;
    private static ?DataHandler $active = null;
    private static bool $running = false;
    /** @var list<array> */
    private static array $runs = [];
    private static ?array $lastSnapshot = null;
    /** @var array<string, true>|null uuids and password hashes of the first snapshot of a test */
    private static ?array $knownTokens = null;
    /** @var list<string> */
    public static array $notes = [];
    private const TOKEN_PATTERN = '/[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}|\$(?:argon2id?\$v=\d+\$m=\d+,t=\d+,p=\d+\$[A-Za-z0-9+\/\\\\]+\$[A-Za-z0-9+\/\\\\]+|2y\$\d\d\$[.\/A-Za-z0-9\\\\]+|hash\$\d+)/';

    public static function begin(): void
    {
        self::$recording = true;
        self::$active = null;
        self::$running = false;
        self::$runs = [];
        self::$lastSnapshot = null;
        self::$knownTokens = null;
        self::$notes = [];
        $hooks = &$GLOBALS['TYPO3_CONF_VARS']['SC_OPTIONS']['t3lib/class.t3lib_tcemain.php'];
        foreach (['processDatamapClass', 'processCmdmapClass'] as $list) {
            unset($hooks[$list][RecordingHook::class], $hooks[$list][RecordingEndHook::class]);
            $hooks[$list] = [RecordingHook::class => RecordingHook::class] + ($hooks[$list] ?? []);
            $hooks[$list][RecordingEndHook::class] = RecordingEndHook::class;
        }
        // Frontend requests of assertions write pages.SYS_LASTCHANGED: a run ends before them
        $container = GeneralUtility::getContainer();
        $container->set('datahandler-oracle.frontend-request', static function (): void {
            Recorder::finishIfIdle();
        });
        $container->get(ListenerProvider::class)->addListener(BeforePageIsResolvedEvent::class, 'datahandler-oracle.frontend-request');
    }

    public static function end(): array
    {
        self::finish();
        self::$recording = false;
        self::$active = null;
        return self::$runs;
    }

    public static function exception(\Throwable $e): void
    {
        if (self::$active !== null && self::$running) {
            self::$runs[count(self::$runs) - 1]['exception'] = ['class' => get_class($e), 'code' => $e->getCode(), 'message' => $e->getMessage()];
        }
    }

    public static function start(DataHandler $dataHandler, string $phase): void
    {
        if (!self::$recording || self::$running || !self::isOutermostCall($phase === 'datamap' ? 'process_datamap' : 'process_cmdmap')) {
            return;
        }
        self::beginRun($dataHandler, $phase);
    }

    /**
     * A public DataHandler method called directly by a test (deleteAction()): a run without end
     * hook, it ends when the next run starts, a frontend request is made or the test ends.
     */
    public static function direct(DataHandler $dataHandler, string $function, int $uid): void
    {
        if (!self::$recording || self::$running) {
            return;
        }
        if (!self::isOutermostCall($function)) {
            self::$notes[] = sprintf(
                'direct %s skipped: recording=%d running=%d frames=%s',
                $function,
                (int)self::$recording,
                (int)self::$running,
                implode(',', array_map(static fn(array $frame): string => $frame['function'], self::dataHandlerFrames()))
            );
            return;
        }
        // deleteAction() unsets its $uidOrRow argument: the uid comes from the hook
        $frame = self::dataHandlerFrames()[0];
        $arguments = $frame['args'] ?? [];
        self::beginRun($dataHandler, ['call' => $function, 'args' => [$arguments[0], $uid, (bool)($arguments[2] ?? false), (bool)($arguments[3] ?? false)]]);
        self::$running = false;
    }

    /**
     * @return list<array> The stack frames of DataHandler entry points
     */
    private static function dataHandlerFrames(): array
    {
        return array_values(array_filter(
            debug_backtrace(DEBUG_BACKTRACE_PROVIDE_OBJECT),
            static fn(array $frame): bool => ($frame['object'] ?? null) instanceof DataHandler
                && in_array($frame['function'], ['process_datamap', 'process_cmdmap', 'deleteAction'], true)
        ));
    }

    private static function isOutermostCall(string $function): bool
    {
        $frames = self::dataHandlerFrames();
        return count($frames) === 1 && $frames[0]['function'] === $function;
    }

    private static function beginRun(DataHandler $dataHandler, string|array $phase): void
    {
        self::finish();
        self::fixTime();
        // Recording must not warm runtime caches (root lines, page TSconfig) the run reads later
        $runtimeBackend = GeneralUtility::makeInstance(CacheManager::class)->getCache('runtime')->getBackend();
        $runtimeData = (fn(): array => [$this->entries, $this->tagsAndEntries])->call($runtimeBackend);
        try {
            $snapshot = self::snapshot();
            $run = self::describeRun($dataHandler, $phase, $snapshot);
        } catch (\Throwable $e) {
            self::$notes[] = 'run not recorded: ' . get_class($e) . ': ' . $e->getMessage();
            return;
        } finally {
            (function () use ($runtimeData): void {
                [$this->entries, $this->tagsAndEntries] = $runtimeData;
            })->call($runtimeBackend);
        }
        self::$active = $dataHandler;
        self::$running = true;
        self::$lastSnapshot = $snapshot;
        self::$runs[] = $run;
    }

    private static function describeRun(DataHandler $dataHandler, string|array $phase, array $snapshot): array
    {
        return [
            'phases' => [$phase],
            'environment' => self::environment(),
            // The first snapshot of a test is usually the data set of several tests
            'before' => self::$lastSnapshot === null ? ['shared' => self::share(['snapshot' => $snapshot])] : self::diff(self::$lastSnapshot, $snapshot),
            'beforeIsDiff' => self::$lastSnapshot !== null,
            'datamap' => self::map($dataHandler->datamap),
            'cmdmap' => self::map($dataHandler->cmdmap),
            'flags' => [
                'enableLogging' => $dataHandler->enableLogging,
                'reverseOrder' => $dataHandler->reverseOrder,
                'isImporting' => $dataHandler->isImporting,
                'dontProcessTransformations' => $dataHandler->dontProcessTransformations,
                'bypassAccessCheckForRecords' => $dataHandler->bypassAccessCheckForRecords,
                'suggestedInsertUids' => self::map($dataHandler->suggestedInsertUids),
                'defaultValues' => self::map($dataHandler->defaultValues),
                'control' => self::map((fn(): array => $this->control)->call($dataHandler)),
            ],
            'user' => self::user($dataHandler->BE_USER),
            'pageTsConfig' => self::pageTsConfig(),
            'sites' => self::sites(),
            // Runs of one start() share the correlation id; the value itself is random
            'correlationId' => (fn(): string => (string)$this->correlationId?->getScope())->call($dataHandler),
            'initial' => [
                'substNEWwithIDs' => self::map($dataHandler->substNEWwithIDs),
                'substNEWwithIDs_table' => self::map($dataHandler->substNEWwithIDs_table),
                'copyMappingArray' => self::map($dataHandler->copyMappingArray),
                'copyMappingArray_merged' => self::map($dataHandler->copyMappingArray_merged),
                'newRelatedIDs' => self::map($dataHandler->newRelatedIDs),
                'autoVersionIdMap' => self::map($dataHandler->autoVersionIdMap),
                'errorLog' => $dataHandler->errorLog,
            ],
        ];
    }

    private static function fixTime(): void
    {
        $GLOBALS['EXEC_TIME'] = DataHandlerOracleTest::EXEC_TIME;
        $GLOBALS['SIM_EXEC_TIME'] = DataHandlerOracleTest::EXEC_TIME;
        $GLOBALS['ACCESS_TIME'] = DataHandlerOracleTest::EXEC_TIME - DataHandlerOracleTest::EXEC_TIME % 60;
        $GLOBALS['SIM_ACCESS_TIME'] = $GLOBALS['ACCESS_TIME'];
        GeneralUtility::makeInstance(Context::class)->setAspect(
            'date',
            new DateTimeAspect(new \DateTimeImmutable('@' . DataHandlerOracleTest::EXEC_TIME))
        );
    }

    /**
     * The end of process_datamap() or process_cmdmap() of the recorded instance: the outermost
     * instance updates the reference index and processes the cache clearing queue right after the
     * last hook, done here to record the state the run leaves before the test continues.
     */
    public static function complete(DataHandler $dataHandler): void
    {
        if (!self::$recording || self::$active !== $dataHandler || !self::$running) {
            return;
        }
        (function (): void {
            $this->referenceIndexUpdater->update();
            $this->processClearCacheQueue();
        })->call($dataHandler);
        self::finish();
    }

    public static function finishIfIdle(): void
    {
        if (!self::$running) {
            self::finish();
        }
    }

    private static function finish(): void
    {
        if (self::$active === null) {
            return;
        }
        $dataHandler = self::$active;
        $index = count(self::$runs) - 1;
        $snapshot = self::snapshot();
        self::$runs[$index]['after'] = self::diff(self::$lastSnapshot ?? [], $snapshot);
        self::$runs[$index]['result'] = [
            'substNEWwithIDs' => self::map($dataHandler->substNEWwithIDs),
            'substNEWwithIDs_table' => self::map($dataHandler->substNEWwithIDs_table),
            'copyMappingArray' => self::map($dataHandler->copyMappingArray),
            'copyMappingArray_merged' => self::map($dataHandler->copyMappingArray_merged),
            'newRelatedIDs' => self::map($dataHandler->newRelatedIDs),
            'autoVersionIdMap' => self::map($dataHandler->autoVersionIdMap),
            'errorLog' => $dataHandler->errorLog,
            'pagetreeNeedsRefresh' => $dataHandler->pagetreeNeedsRefresh,
        ];
        self::$lastSnapshot = $snapshot;
        self::$active = null;
        self::$running = false;
    }

    /**
     * A PHP array as list of [key, value] pairs, keeping key types and order.
     */
    public static function map(mixed $value): mixed
    {
        if (!is_array($value)) {
            if ($value instanceof \DateTimeInterface) {
                return ['object' => get_class($value), 'properties' => json_decode(json_encode($value), true)];
            }
            if (is_object($value)) {
                return ['object' => get_class($value)];
            }
            return $value;
        }
        $pairs = [];
        foreach ($value as $key => $item) {
            $pairs[] = [$key, self::map($item)];
        }
        return ['a' => $pairs];
    }

    public static function json(mixed $data): string
    {
        return json_encode(
            $data,
            JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRESERVE_ZERO_FRACTION | JSON_THROW_ON_ERROR | JSON_INVALID_UTF8_SUBSTITUTE
        );
    }

    private static function share(array $data): string
    {
        $hash = md5(self::json($data));
        self::$shared[$hash] ??= $data;
        return $hash;
    }

    private static function environment(): array
    {
        $connection = GeneralUtility::makeInstance(ConnectionPool::class)->getConnectionByName('Default');
        $schema = self::isSqlite()
            ? $connection->executeQuery(
                'SELECT sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE \'sqlite_%\' ORDER BY rowid'
            )->fetchFirstColumn()
            : \TYPO3\CMS\RustOracle\Schema\StoredSchema::statements($connection);
        $columnTypes = [];
        foreach (self::tables() as $table) {
            $tableInfo = $connection->getSchemaInformation()->getTableInfo($table);
            foreach ($tableInfo->getColumnNames() as $columnName) {
                $columnTypes[$table][$columnName] = Type::getTypeRegistry()->lookupName($tableInfo->getColumnInfo($columnName)->getType());
            }
        }
        $languageService = $GLOBALS['LANG'] ?? GeneralUtility::makeInstance(LanguageServiceFactory::class)->create('default');
        $labels = [];
        foreach ($GLOBALS['TCA'] as $configuration) {
            foreach (['prependAtCopy', 'title'] as $key) {
                $label = $configuration['ctrl'][$key] ?? '';
                if (is_string($label) && $label !== '') {
                    $labels[$label] = $languageService->sL($label);
                }
            }
        }
        foreach (['LLL:EXT:core/Resources/Private/Language/locallang_tca.xlf:pages.translateToMessage', 'LLL:EXT:core/Resources/Private/Language/locallang_misc.xlf:translateToMessage'] as $label) {
            $labels[$label] = $languageService->sL($label);
        }
        return [
            'tca' => self::share(['tca' => self::stripTca(self::effectiveTca())]),
            'schema' => self::share(['schema' => $schema, 'columnTypes' => $columnTypes]),
            'labels' => $labels,
            'timezone' => date_default_timezone_get(),
            'workspacesLoaded' => \TYPO3\CMS\Core\Utility\ExtensionManagementUtility::isLoaded('workspaces'),
            'defaultPermissions' => $GLOBALS['TYPO3_CONF_VARS']['BE']['defaultPermissions'] ?? null,
            'passwordHashing' => [
                'BE' => $GLOBALS['TYPO3_CONF_VARS']['BE']['passwordHashing'] ?? null,
                'FE' => $GLOBALS['TYPO3_CONF_VARS']['FE']['passwordHashing'] ?? null,
            ],
            'systemMaintainers' => array_values(array_map('intval', $GLOBALS['TYPO3_CONF_VARS']['SYS']['systemMaintainers'] ?? [])),
            'rte' => self::rte(),
        ];
    }

    /**
     * What the rich text transformation reads besides the TCA and the page TSconfig.
     */
    private static function rte(): array
    {
        $request = $GLOBALS['TYPO3_REQUEST'] ?? null;
        $normalizedParams = $request instanceof \Psr\Http\Message\ServerRequestInterface ? $request->getAttribute('normalizedParams') : null;
        return [
            'htmlSanitizeRte' => ($GLOBALS['TYPO3_CONF_VARS']['SYS']['features']['security.backend.htmlSanitizeRte'] ?? null) === true,
            'presets' => $GLOBALS['TYPO3_CONF_VARS']['RTE']['Presets'] ?? [],
            'htmlSanitizer' => $GLOBALS['TYPO3_CONF_VARS']['SYS']['htmlSanitizer'] ?? [],
            'linkHandler' => $GLOBALS['TYPO3_CONF_VARS']['SYS']['linkHandler'] ?? [],
            'defaultScheme' => (string)($GLOBALS['TYPO3_CONF_VARS']['SYS']['defaultScheme'] ?? ''),
            'requestHost' => $normalizedParams?->getRequestHost(),
        ];
    }

    /**
     * $GLOBALS['TCA'] with the ctrl sections the TcaSchemaFactory has built its schemata from,
     * which the DataHandler reads: they differ when a test changes the TCA without rebuilding the
     * schemata or the schemata were rebuilt from the cache.
     */
    private static function effectiveTca(): array
    {
        $tca = $GLOBALS['TCA'];
        foreach (GeneralUtility::makeInstance(TcaSchemaFactory::class)->all() as $name => $schema) {
            if (isset($tca[$name])) {
                $tca[$name]['ctrl'] = $schema->getRawConfiguration();
            }
        }
        return $tca;
    }

    /**
     * The TCA without the labels and descriptions of columns and select items, which the
     * DataHandler does not read.
     */
    private static function stripTca(array $tca): array
    {
        $strip = static function (array $configuration) use (&$strip): array {
            unset($configuration['label'], $configuration['description'], $configuration['icon'], $configuration['iconOverlay']);
            foreach ($configuration as $key => $value) {
                if (is_array($value)) {
                    $configuration[$key] = $strip($value);
                }
            }
            return $configuration;
        };
        foreach ($tca as $table => $definition) {
            foreach ($definition['columns'] ?? [] as $field => $column) {
                $tca[$table]['columns'][$field] = $strip($column);
            }
            unset($tca[$table]['ctrl']['iconfile'], $tca[$table]['ctrl']['typeicon_classes']);
        }
        return $tca;
    }

    /**
     * @return list<string>
     */
    private static function tables(): array
    {
        $connection = GeneralUtility::makeInstance(ConnectionPool::class)->getConnectionByName('Default');
        $tables = self::isSqlite()
            ? $connection->executeQuery(
                'SELECT name FROM sqlite_master WHERE type = \'table\' AND name NOT LIKE \'sqlite_%\' ORDER BY rowid'
            )->fetchFirstColumn()
            : $connection->createSchemaManager()->listTableNames();
        return array_values(array_filter(
            $tables,
            static fn(string $table): bool => !str_starts_with($table, 'cache_')
                && !in_array($table, ['be_sessions', 'fe_sessions', 'sys_registry', 'sys_http_report', 'sys_messenger_messages', 'sys_lockedrecords'], true)
        ));
    }

    private static function isSqlite(): bool
    {
        $connection = GeneralUtility::makeInstance(ConnectionPool::class)->getConnectionByName('Default');
        return $connection->getDatabasePlatform() instanceof \Doctrine\DBAL\Platforms\SQLitePlatform;
    }

    /**
     * The order of the rows of a snapshot: on SQLite that of their creation. The other systems
     * have none, there it is the primary key, or all columns of a table without one.
     */
    private static function order(string $table): string
    {
        static $orders = [];
        if (self::isSqlite()) {
            return 'rowid';
        }
        if (!isset($orders[$table])) {
            $connection = GeneralUtility::makeInstance(ConnectionPool::class)->getConnectionByName('Default');
            $definition = $connection->createSchemaManager()->introspectTable($table);
            $columns = $definition->getPrimaryKey()?->getColumns() ?? array_keys($definition->getColumns());
            $orders[$table] = implode(', ', array_map($connection->quoteIdentifier(...), $columns));
        }
        return $orders[$table];
    }

    /**
     * The highest value each table has given out, as SQLite keeps it in `sqlite_sequence`.
     */
    private static function sequences(): array
    {
        $connection = GeneralUtility::makeInstance(ConnectionPool::class)->getConnectionByName('Default');
        $platform = $connection->getDatabasePlatform();
        if ($platform instanceof \Doctrine\DBAL\Platforms\SQLitePlatform) {
            return $connection->executeQuery('SELECT name, seq FROM sqlite_sequence ORDER BY name')->fetchAllAssociative();
        }
        if ($platform instanceof \Doctrine\DBAL\Platforms\PostgreSQLPlatform) {
            return $connection->executeQuery(
                'SELECT c.relname AS name, s.last_value AS seq FROM pg_sequences s'
                . ' JOIN pg_class q ON q.relname = s.sequencename JOIN pg_depend d ON d.objid = q.oid AND d.deptype IN (\'a\', \'i\')'
                . ' JOIN pg_class c ON c.oid = d.refobjid WHERE s.schemaname = current_schema() AND s.last_value IS NOT NULL ORDER BY c.relname'
            )->fetchAllAssociative();
        }
        try {
            // MySQL 8 answers from a cache otherwise
            $connection->executeStatement('SET SESSION information_schema_stats_expiry = 0');
        } catch (\Throwable) {
        }
        return $connection->executeQuery(
            'SELECT TABLE_NAME AS name, AUTO_INCREMENT - 1 AS seq FROM information_schema.TABLES'
            . ' WHERE TABLE_SCHEMA = DATABASE() AND AUTO_INCREMENT > 1 ORDER BY TABLE_NAME'
        )->fetchAllAssociative();
    }

    /**
     * All rows of all non-empty tables in the order of `order()`, plus the counters of the tables.
     */
    private static function snapshot(): array
    {
        $connection = GeneralUtility::makeInstance(ConnectionPool::class)->getConnectionByName('Default');
        $snapshot = [];
        foreach (self::tables() as $table) {
            $rows = $connection->executeQuery('SELECT * FROM ' . $connection->quoteIdentifier($table) . ' ORDER BY ' . self::order($table))->fetchAllAssociative();
            if ($rows !== []) {
                $snapshot[$table] = $rows;
            }
        }
        $sequence = array_values(array_filter(self::sequences(), static fn(array $row): bool => !str_starts_with($row['name'], 'cache_')));
        if ($sequence !== []) {
            $snapshot['sqlite_sequence'] = $sequence;
        }
        return self::normalize($snapshot);
    }

    /**
     * Replaces random values with placeholders in order of appearance: the correlation id scope of
     * sys_history and values of TCA type "uuid".
     */
    private static function normalize(array $snapshot): array
    {
        $scopes = [];
        foreach ($snapshot['sys_history'] ?? [] as $index => $row) {
            $snapshot['sys_history'][$index]['correlation_id'] = preg_replace_callback(
                '/^([0-9a-f]{4}\$)([A-Za-z0-9_-]+):/',
                static function (array $matches) use (&$scopes): string {
                    $scopes[$matches[2]] ??= 'scope' . (count($scopes) + 1);
                    return $matches[1] . $scopes[$matches[2]] . ':';
                },
                (string)$row['correlation_id']
            );
        }
        // Values generated randomly by the run (uuids, password hashes) become placeholders in order
        // of appearance; values of the first snapshot of the test are kept
        if (self::$knownTokens === null) {
            self::$knownTokens = [];
            array_walk_recursive($snapshot, static function (mixed $value): void {
                if (is_string($value) && preg_match_all(self::TOKEN_PATTERN, $value, $matches)) {
                    foreach ($matches[0] as $token) {
                        self::$knownTokens[str_replace('\\/', '/', $token)] = true;
                    }
                }
            });
        }
        $placeholders = [];
        $uuidCount = 0;
        $hashCount = 0;
        foreach ($snapshot as $table => $rows) {
            foreach ($rows as $index => $row) {
                foreach ($row as $field => $value) {
                    if (!is_string($value) || !preg_match(self::TOKEN_PATTERN, $value)) {
                        continue;
                    }
                    $snapshot[$table][$index][$field] = preg_replace_callback(
                        self::TOKEN_PATTERN,
                        static function (array $matches) use (&$placeholders, &$uuidCount, &$hashCount): string {
                            $token = $matches[0];
                            // The same value escaped in JSON gets the same placeholder
                            $canonical = str_replace('\\/', '/', $token);
                            if (isset(self::$knownTokens[$canonical])) {
                                return $token;
                            }
                            return $placeholders[$canonical] ??= str_starts_with($token, '$')
                                ? '$hash$' . (++$hashCount)
                                : sprintf('00000000-0000-4000-8000-%012d', ++$uuidCount);
                        },
                        $value
                    );
                }
            }
        }
        return $snapshot;
    }

    /**
     * The tables of $to that differ from $from; tables only in $from map to an empty list.
     */
    private static function diff(array $from, array $to): array
    {
        $diff = [];
        foreach ($to as $table => $rows) {
            if (($from[$table] ?? null) !== $rows) {
                $diff[$table] = $rows;
            }
        }
        foreach ($from as $table => $_) {
            if (!isset($to[$table])) {
                $diff[$table] = [];
            }
        }
        return $diff;
    }

    private static function user(BackendUserAuthentication $user): array
    {
        return [
            'user' => self::map($user->user),
            'groupData' => self::map($user->groupData),
            'userGroupsUID' => array_values(array_map('intval', $user->userGroupsUID)),
            'workspace' => $user->workspace,
            'firstMainGroup' => $user->firstMainGroup,
            'uc' => self::map($user->uc),
            'tsConfig' => self::map($user->getTSConfig()),
            'isAdmin' => $user->isAdmin(),
            'isSystemMaintainer' => $user->isSystemMaintainer(),
        ];
    }

    /**
     * The parts of the page TSconfig the DataHandler reads (with the rich text transformation),
     * for page 0 and every page.
     */
    private static function pageTsConfig(): array
    {
        $connection = GeneralUtility::makeInstance(ConnectionPool::class)->getConnectionByName('Default');
        $pageIds = array_map('intval', $connection->executeQuery('SELECT uid FROM pages ORDER BY uid')->fetchFirstColumn());
        $configurations = [];
        $pages = [];
        foreach ([0, ...$pageIds] as $pageId) {
            $tsConfig = BackendUtility::getPagesTSconfig($pageId);
            $subset = [];
            foreach (['TCEMAIN.', 'TCAdefaults.', 'RTE.'] as $key) {
                if (isset($tsConfig[$key])) {
                    $subset[$key] = $tsConfig[$key];
                }
            }
            if (isset($tsConfig['mod.']['SHARED.']['disableLanguages'])) {
                $subset['mod.']['SHARED.']['disableLanguages'] = $tsConfig['mod.']['SHARED.']['disableLanguages'];
            }
            $json = self::json($subset);
            $configurations[$json] ??= count($configurations);
            $pages[] = [$pageId, $configurations[$json]];
        }
        return [
            'configurations' => array_map(static fn(string $json): mixed => self::map(json_decode($json, true)), array_keys($configurations)),
            'pages' => $pages,
        ];
    }

    private static function sites(): array
    {
        $sites = [];
        foreach (GeneralUtility::makeInstance(SiteFinder::class)->getAllSites(false) as $site) {
            $languages = [];
            foreach ($site->getAllLanguages() as $language) {
                $languages[] = [
                    'languageId' => $language->getLanguageId(),
                    'title' => $language->getTitle(),
                    'enabled' => $language->isEnabled(),
                ];
            }
            $sites[] = ['identifier' => $site->getIdentifier(), 'rootPageId' => $site->getRootPageId(), 'languages' => $languages];
        }
        return $sites;
    }
}

/**
 * Registered first for both the data map and the command map hooks of every DataHandler instance.
 */
final class RecordingHook
{
    public function processDatamap_beforeStart(DataHandler $dataHandler): void
    {
        Recorder::start($dataHandler, 'datamap');
    }

    public function processCmdmap_beforeStart(DataHandler $dataHandler): void
    {
        Recorder::start($dataHandler, 'cmdmap');
    }

    public function processCmdmap_deleteAction(string $table, int $uid, array $record, mixed &$recordWasDeleted, DataHandler $dataHandler): void
    {
        Recorder::direct($dataHandler, 'deleteAction', $uid);
    }
}

/**
 * Registered last for the end hooks of the data map and the command map.
 */
final class RecordingEndHook
{
    public function processDatamap_afterAllOperations(DataHandler $dataHandler): void
    {
        Recorder::complete($dataHandler);
    }

    public function processCmdmap_afterFinish(DataHandler $dataHandler): void
    {
        Recorder::complete($dataHandler);
    }
}
