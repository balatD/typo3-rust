<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Resource;

use PHPUnit\Framework\AssertionFailedError;
use PHPUnit\Framework\Attributes\DataProvider;
use PHPUnit\Framework\Attributes\DataProviderExternal;
use PHPUnit\Framework\Attributes\Group;
use PHPUnit\Framework\Attributes\Test;
use PHPUnit\Framework\SkippedTest;
use PHPUnit\Framework\TestCase;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Schema\TcaSchemaFactory;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\TestingFramework\Core\Functional\Framework\DataHandling\DataSet;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

/**
 * Records what the upstream tests of FAL do, for the Rust port.
 *
 * The upstream test classes are final, so this test drives them itself: it creates each test
 * case, runs setUp(), the test method and tearDown(), and records the outcome of the method
 * (passed, failed assertion, exception) with the database and the file system of the test
 * instance before and after the method. The CSV data sets a test class imports are recorded as
 * the rows they insert, captured in a transaction that is rolled back.
 *
 * Paths are normalized to /instance (the test instance) and /repository (this checkout);
 * timestamps of the test run become "@time", unique ids "@uniqid", temporary file numbers "@n".
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/resource/oracle/ResourceOracleTest.php
 */
final class ResourceOracleTest extends TestCase
{
    private const NAMESPACE = 'TYPO3\\CMS\\Core\\Tests\\';

    /**
     * Upstream test classes by group, relative to the namespace of the core tests.
     */
    private const GROUPS = [
        'StorageRepository' => 'Functional\\Resource\\StorageRepositoryTest',
        'ResourceStorage' => 'Functional\\Resource\\ResourceStorageTest',
        'ResourceStorageMoveFile' => 'Functional\\Resource\\ResourceStorageMoveFileTest',
        'LocalDriver' => 'Functional\\Resource\\Driver\\LocalDriverTest',
        'ResourceFactory' => 'Functional\\Resource\\ResourceFactoryTest',
        'FileRepository' => 'Functional\\Resource\\FileRepositoryTest',
        'FileReference' => 'Functional\\Resource\\FileReferenceTest',
        'MetaDataAspect' => 'Functional\\Resource\\MetaDataAspectTest',
        'DefaultUploadFolderResolver' => 'Functional\\Resource\\DefaultUploadFolderResolverTest',
        'ProcessedFile' => 'Functional\\Resource\\ProcessedFileTest',
        'SynchronizeFolderRelations' => 'Functional\\Resource\\SynchronizeFolderRelationsTest',
        'MimeTypeCompatibilityTypeGuesser' => 'Functional\\Resource\\MimeTypeCompatibilityTypeGuesserTest',
        'RelativeCssPathFixer' => 'Functional\\Resource\\RelativeCssPathFixerTest',
        'Index-FileIndexRepository' => 'Functional\\Resource\\Index\\FileIndexRepositoryTest',
        'Index-Indexer' => 'Functional\\Resource\\Index\\IndexerTest',
        'Index-MetaDataRepository' => 'Functional\\Resource\\Index\\MetaDataRepositoryTest',
        'Index-ExtractorRegistry' => 'Functional\\Resource\\Index\\ExtractorRegistryTest',
        'Search-FileSearchQuery' => 'Functional\\Resource\\Search\\FileSearchQueryTest',
        'Security-SvgSanitizer' => 'Functional\\Resource\\Security\\SvgSanitizerTest',
        'Service-ExtractorService' => 'Functional\\Resource\\Service\\ExtractorServiceTest',
        'Service-ResourceConsistencyService' => 'Functional\\Resource\\Service\\ResourceConsistencyServiceTest',
        'TextExtraction-PlainTextExtractor' => 'Functional\\Resource\\TextExtraction\\PlainTextExtractorTest',
        'OnlineMedia-PreviewProcessing' => 'Functional\\Resource\\OnlineMedia\\Processing\\PreviewProcessingTest',
        'Unit-File' => 'Unit\\Resource\\FileTest',
        'Unit-Folder' => 'Unit\\Resource\\FolderTest',
        'Unit-FileReference' => 'Unit\\Resource\\FileReferenceTest',
        'Unit-ProcessedFile' => 'Unit\\Resource\\ProcessedFileTest',
        'Unit-MetaDataAspect' => 'Unit\\Resource\\MetaDataAspectTest',
        'Unit-AbstractFile' => 'Unit\\Resource\\AbstractFileTest',
        'Unit-StorageRepository' => 'Unit\\Resource\\StorageRepositoryTest',
        'Unit-FileNameValidator' => 'Unit\\Resource\\Security\\FileNameValidatorTest',
        'Unit-FileNameFilter' => 'Unit\\Resource\\Filter\\FileNameFilterTest',
        'Unit-FileExtensionFilter' => 'Unit\\Resource\\Utility\\FileExtensionFilterTest',
        'Unit-AbstractDriver' => 'Unit\\Resource\\Driver\\AbstractDriverTest',
        'Unit-AbstractHierarchicalFilesystemDriver' => 'Unit\\Resource\\Driver\\AbstractHierarchicalFilesystemDriverTest',
        'Unit-DriverRegistry' => 'Unit\\Resource\\Driver\\DriverRegistryTest',
        'Unit-Indexer' => 'Unit\\Resource\\Index\\IndexerTest',
        'Unit-ImageProcessingInstructions' => 'Unit\\Imaging\\ImageProcessingInstructionsTest',
        'Unit-Dimension' => 'Unit\\Imaging\\DimensionTest',
        'Unit-ImageDimension' => 'Unit\\Imaging\\ImageDimensionTest',
        'Unit-GraphicalFunctions' => 'Unit\\Imaging\\GraphicalFunctionsTest',
        'Unit-CropVariantCollection' => 'Unit\\Imaging\\ImageManipulation\\CropVariantCollectionTest',
        'Unit-CropVariant' => 'Unit\\Imaging\\ImageManipulation\\CropVariantTest',
        'Unit-Area' => 'Unit\\Imaging\\ImageManipulation\\AreaTest',
    ];

    /** Paths below the instance the file system snapshot leaves out. */
    private const EXCLUDED_PATHS = [
        'typo3', 'typo3conf', 'index.php', 'vendor', 'typo3temp/var/cache', 'typo3temp/var/log',
        'typo3temp/var/lock', 'typo3temp/var/session', 'typo3temp/var/charset', 'typo3temp/var/labels',
        'typo3temp/var/.htaccess', 'typo3temp/var/build', 'typo3temp/var/di',
    ];

    /** @var array<string, list<array>> */
    private static array $tests = [];
    /** @var array<string, mixed> */
    private static array $shared = [];
    /** @var array<string, array> CSV data sets by path */
    private static array $dataSets = [];

    public static function scenarios(): \Generator
    {
        try {
            \TYPO3\CMS\Core\Core\Environment::getPublicPath();
        } catch (\Throwable) {
            // Data providers of unit tests expect the environment of the unit test bootstrap
            \TYPO3\CMS\Core\Core\Environment::initialize(
                new \TYPO3\CMS\Core\Core\ApplicationContext('Testing'),
                true,
                false,
                rtrim(ORIGINAL_ROOT, '/'),
                rtrim(ORIGINAL_ROOT, '/'),
                ORIGINAL_ROOT . 'typo3temp/var',
                ORIGINAL_ROOT . 'typo3conf',
                ORIGINAL_ROOT . 'index.php',
                'UNIX'
            );
        }
        $only = getenv('RUST_ORACLE_GROUPS') ?: '';
        $selected = $only === '' ? null : array_map('trim', explode(',', $only));
        foreach (self::GROUPS as $group => $relativeClass) {
            if ($selected !== null && !in_array($group, $selected, true)) {
                continue;
            }
            $class = self::NAMESPACE . $relativeClass;
            $reflection = new \ReflectionClass($class);
            foreach ($reflection->getMethods(\ReflectionMethod::IS_PUBLIC) as $method) {
                if ($method->getAttributes(Test::class) === []) {
                    continue;
                }
                foreach ($method->getAttributes(Group::class) as $groupAttribute) {
                    if (in_array($groupAttribute->getArguments()[0] ?? '', ['not-sqlite', 'not-pdo_sqlite'], true)) {
                        continue 2;
                    }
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
        $entry = ['name' => $method . ($dataName !== '' ? ' with ' . $dataName : '')];
        $entry['arguments'] = Snapshot::describeArguments($arguments);
        $test = new $class($method);
        $start = time();
        try {
            (new \ReflectionMethod($test, 'setUp'))->invoke($test);
        } catch (SkippedTest $e) {
            $entry['outcome'] = 'skipped: ' . $e->getMessage();
            self::$tests[$group][] = $entry;
            self::assertTrue(true);
            return;
        }
        $instancePath = $test instanceof FunctionalTestCase
            ? (string)(new \ReflectionProperty(FunctionalTestCase::class, 'instancePath'))->getValue($test)
            : null;
        $snapshot = new Snapshot($instancePath, $start);
        if ($instancePath !== null) {
            self::captureDataSets($class, $snapshot);
            $entry['environment'] = self::share($snapshot->normalize(['tca' => Snapshot::effectiveTca(), 'schema' => Snapshot::schema()]));
            $entry['configuration'] = $snapshot->normalize(Snapshot::configuration());
            $entry['before'] = self::share($snapshot->normalize(['database' => $snapshot->database(), 'files' => $snapshot->files(self::EXCLUDED_PATHS)]));
        }
        try {
            $test->$method(...$arguments);
            $entry['outcome'] = 'passed';
        } catch (SkippedTest $e) {
            $entry['outcome'] = 'skipped: ' . $e->getMessage();
        } catch (AssertionFailedError $e) {
            $entry['outcome'] = 'failed: ' . substr($e->getMessage(), 0, 2000);
        } catch (\Throwable $e) {
            $entry['outcome'] = 'exception';
            $entry['exception'] = $snapshot->normalize([
                'class' => get_class($e),
                'code' => $e->getCode(),
                'message' => $e->getMessage(),
            ]);
        }
        if ($instancePath !== null) {
            $snapshot->end = time();
            $before = json_decode(self::sharedJson($entry['before']), true);
            $after = $snapshot->normalize(['database' => $snapshot->database(), 'files' => $snapshot->files(self::EXCLUDED_PATHS)]);
            $entry['after'] = [
                'database' => Snapshot::diff($before['database'], $after['database']),
                'files' => Snapshot::diff($before['files'], $after['files']),
            ];
        }
        try {
            (new \ReflectionMethod($test, 'tearDown'))->invoke($test);
        } catch (\Throwable $e) {
            $entry['tearDown'] = substr($e->getMessage(), 0, 2000);
        }
        self::$tests[$group][] = $entry;
        self::assertTrue(true);
    }

    /**
     * The rows the CSV data sets of a test class insert, captured once per data set in a
     * transaction that is rolled back.
     */
    private static function captureDataSets(string $class, Snapshot $snapshot): void
    {
        $file = (new \ReflectionClass($class))->getFileName();
        preg_match_all('/importCSVDataSet\(__DIR__ \. \'([^\']+)\'\)/', (string)file_get_contents($file), $matches);
        $connection = GeneralUtility::makeInstance(ConnectionPool::class)->getConnectionByName('Default');
        foreach (array_unique($matches[1]) as $relative) {
            $path = realpath(dirname($file) . $relative);
            if ($path === false) {
                continue;
            }
            $key = $snapshot->normalizePath($path);
            if (isset(self::$dataSets[$key])) {
                continue;
            }
            $before = $snapshot->database();
            $connection->beginTransaction();
            try {
                DataSet::import($path);
                $after = $snapshot->database();
                $rows = [];
                foreach ($after as $table => $tableRows) {
                    if ($table === 'sqlite_sequence') {
                        continue;
                    }
                    $previous = $before[$table] ?? [];
                    $added = array_values(array_filter($tableRows, static fn(array $row): bool => !in_array($row, $previous, true)));
                    if ($added !== []) {
                        $rows[] = ['table' => $table, 'rows' => $added];
                    }
                }
                self::$dataSets[$key] = $snapshot->normalize(['inserts' => $rows]);
            } catch (\Throwable $e) {
                self::$dataSets[$key] = ['error' => $e->getMessage()];
            } finally {
                $connection->rollBack();
            }
        }
    }

    private static function share(array $data): string
    {
        $json = Snapshot::json($data);
        $hash = md5($json);
        self::$shared[$hash] ??= $json;
        return $hash;
    }

    private static function sharedJson(string $hash): string
    {
        return self::$shared[$hash];
    }

    public static function tearDownAfterClass(): void
    {
        parent::tearDownAfterClass();
        $directory = __DIR__ . '/../tests/fixtures';
        @mkdir($directory . '/shared', 0777, true);
        foreach (self::$shared as $hash => $json) {
            file_put_contents($directory . '/shared/' . $hash . '.json', $json . "\n");
        }
        if (self::$dataSets !== []) {
            $existing = is_file($directory . '/datasets.json') ? json_decode((string)file_get_contents($directory . '/datasets.json'), true) : [];
            $dataSets = array_merge($existing ?: [], self::$dataSets);
            ksort($dataSets);
            file_put_contents($directory . '/datasets.json', Snapshot::json($dataSets) . "\n");
        }
        foreach (self::$tests as $group => $tests) {
            $lines = array_map(static fn(array $test): string => Snapshot::json($test), $tests);
            file_put_contents(
                $directory . '/' . $group . '.json',
                '{"group": ' . Snapshot::json($group) . ', "tests": [' . "\n" . implode(",\n", $lines) . "\n]}\n"
            );
        }
    }
}

/**
 * Database and file system snapshots of a test instance, normalized for the comparison with the
 * Rust port.
 */
final class Snapshot
{
    public int $end;
    private string $root;

    public function __construct(private ?string $instancePath, private int $start)
    {
        $this->end = $start + 3600;
        $this->root = rtrim(ORIGINAL_ROOT, '/');
    }

    public static function json(mixed $data): string
    {
        return json_encode(
            $data,
            JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRESERVE_ZERO_FRACTION | JSON_THROW_ON_ERROR | JSON_INVALID_UTF8_SUBSTITUTE
        );
    }

    public function normalizePath(string $path): string
    {
        if ($this->instancePath !== null) {
            $path = str_replace($this->instancePath, '/instance', $path);
        }
        return str_replace($this->root, '/repository', $path);
    }

    /**
     * Paths, unique ids, temporary file numbers and timestamps of the run.
     */
    public function normalize(mixed $data): mixed
    {
        if (is_array($data)) {
            $normalized = [];
            foreach ($data as $key => $value) {
                $normalized[is_string($key) ? $this->normalizeString($key) : $key] = $this->normalize($value);
            }
            return $normalized;
        }
        if (is_int($data) && $data >= $this->start - 120 && $data <= $this->end + 120) {
            return '@time';
        }
        if (is_string($data)) {
            if (preg_match('/^\d{10}$/', $data) && (int)$data >= $this->start - 120 && (int)$data <= $this->end + 120) {
                return '@time';
            }
            return $this->normalizeString($data);
        }
        return $data;
    }

    private function normalizeString(string $value): string
    {
        $value = $this->normalizePath($value);
        $value = preg_replace('/(?<![0-9a-f])[0-9a-f]{13}[0-9]{9}(?![0-9a-f])/', '@uniqid', $value) ?? $value;
        return preg_replace('/(fal-tempfile-|transient\/[A-Za-z_-]*?)[0-9]{5,}/', '$1@n', $value) ?? $value;
    }

    public static function describeArguments(array $arguments): array
    {
        return array_map(static function (mixed $argument): mixed {
            if ($argument instanceof \Closure) {
                return ['closure' => true];
            }
            if (is_object($argument)) {
                return ['object' => get_class($argument)];
            }
            if (is_array($argument)) {
                return self::describeArguments($argument);
            }
            if (is_float($argument) && !is_finite($argument)) {
                return ['float' => (string)$argument];
            }
            return $argument;
        }, $arguments);
    }

    /**
     * @return list<string>
     */
    private static function tables(): array
    {
        $connection = GeneralUtility::makeInstance(ConnectionPool::class)->getConnectionByName('Default');
        $tables = $connection->executeQuery(
            'SELECT name FROM sqlite_master WHERE type = \'table\' AND name NOT LIKE \'sqlite_%\' ORDER BY rowid'
        )->fetchFirstColumn();
        return array_values(array_filter(
            $tables,
            static fn(string $table): bool => !str_starts_with($table, 'cache_')
                && !in_array($table, ['be_sessions', 'fe_sessions', 'sys_http_report', 'sys_messenger_messages', 'sys_lockedrecords'], true)
        ));
    }

    /**
     * All rows of all non-empty tables in rowid order, plus the AUTOINCREMENT counters.
     */
    public function database(): array
    {
        $connection = GeneralUtility::makeInstance(ConnectionPool::class)->getConnectionByName('Default');
        $snapshot = [];
        foreach (self::tables() as $table) {
            $rows = $connection->executeQuery('SELECT * FROM ' . $connection->quoteIdentifier($table) . ' ORDER BY rowid')->fetchAllAssociative();
            if ($rows !== []) {
                $snapshot[$table] = $rows;
            }
        }
        $sequence = $connection->executeQuery('SELECT name, seq FROM sqlite_sequence ORDER BY name')->fetchAllAssociative();
        $sequence = array_values(array_filter($sequence, static fn(array $row): bool => !str_starts_with($row['name'], 'cache_')));
        if ($sequence !== []) {
            $snapshot['sqlite_sequence'] = $sequence;
        }
        return $snapshot;
    }

    /**
     * Files, directories and links below the instance by relative path: modes, sizes, hashes and
     * the content of files up to 256 KB.
     */
    public function files(array $excluded): array
    {
        $files = [];
        $root = $this->instancePath;
        $walk = static function (string $directory, string $prefix) use (&$walk, &$files, $excluded): void {
            $entries = @scandir($directory);
            if ($entries === false) {
                return;
            }
            foreach ($entries as $name) {
                if ($name === '.' || $name === '..') {
                    continue;
                }
                $relative = $prefix . $name;
                if (in_array($relative, $excluded, true)) {
                    continue;
                }
                $path = $directory . '/' . $name;
                if (is_link($path)) {
                    $files[$relative] = ['type' => 'link', 'target' => readlink($path)];
                } elseif (is_dir($path)) {
                    $files[$relative] = ['type' => 'dir', 'mode' => fileperms($path) & 0777];
                    $walk($path, $relative . '/');
                } else {
                    $content = (string)@file_get_contents($path);
                    $entry = ['type' => 'file', 'mode' => fileperms($path) & 0777, 'size' => strlen($content)];
                    if (mb_check_encoding($content, 'UTF-8') && strlen($content) <= 262144) {
                        // Text is normalized like other values (unique ids in generated content)
                        $entry['text'] = $content;
                    } else {
                        $entry['sha1'] = sha1($content);
                        if (strlen($content) <= 262144) {
                            $entry['content'] = base64_encode($content);
                        }
                    }
                    $files[$relative] = $entry;
                }
            }
        };
        $walk($root, '');
        ksort($files, SORT_STRING);
        return $files;
    }

    /**
     * The tables of $to that differ from $from; tables only in $from map to an empty list.
     */
    public static function diff(array $from, array $to): array
    {
        $diff = [];
        foreach ($to as $key => $value) {
            if (!array_key_exists($key, $from) || $from[$key] !== $value) {
                $diff[$key] = $value;
            }
        }
        foreach ($from as $key => $_) {
            if (!array_key_exists($key, $to)) {
                $diff[$key] = null;
            }
        }
        return $diff;
    }

    public static function schema(): array
    {
        $connection = GeneralUtility::makeInstance(ConnectionPool::class)->getConnectionByName('Default');
        return $connection->executeQuery(
            'SELECT sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE \'sqlite_%\' ORDER BY rowid'
        )->fetchFirstColumn();
    }

    /**
     * $GLOBALS['TCA'] with the ctrl sections the schemata are built from, without labels.
     */
    public static function effectiveTca(): array
    {
        $tca = $GLOBALS['TCA'];
        foreach (GeneralUtility::makeInstance(TcaSchemaFactory::class)->all() as $name => $schema) {
            if (isset($tca[$name])) {
                $tca[$name]['ctrl'] = $schema->getRawConfiguration();
            }
        }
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
     * The parts of $GLOBALS['TYPO3_CONF_VARS'] FAL reads.
     */
    public static function configuration(): array
    {
        $conf = $GLOBALS['TYPO3_CONF_VARS'];
        return [
            'BE' => [
                'fileDenyPattern' => $conf['BE']['fileDenyPattern'] ?? null,
                'fileadminDir' => $conf['BE']['fileadminDir'] ?? null,
                'lockRootPath' => $conf['BE']['lockRootPath'] ?? null,
            ],
            'SYS' => [
                'fileCreateMask' => $conf['SYS']['fileCreateMask'] ?? null,
                'folderCreateMask' => $conf['SYS']['folderCreateMask'] ?? null,
                'createGroup' => $conf['SYS']['createGroup'] ?? null,
                'UTF8filesystem' => $conf['SYS']['UTF8filesystem'] ?? null,
                'textfile_ext' => $conf['SYS']['textfile_ext'] ?? null,
                'mediafile_ext' => $conf['SYS']['mediafile_ext'] ?? null,
                'miscfile_ext' => $conf['SYS']['miscfile_ext'] ?? null,
                'FileInfo' => $conf['SYS']['FileInfo'] ?? null,
                'encryptionKey' => $conf['SYS']['encryptionKey'] ?? null,
                'features' => [
                    'security.system.enforceFileExtensionMimeTypeConsistency' => $conf['SYS']['features']['security.system.enforceFileExtensionMimeTypeConsistency'] ?? null,
                    'security.system.enforceAllowedFileExtensions' => $conf['SYS']['features']['security.system.enforceAllowedFileExtensions'] ?? null,
                    'frontend.cache.autoTagging' => $conf['SYS']['features']['frontend.cache.autoTagging'] ?? null,
                ],
            ],
            'GFX' => $conf['GFX'] ?? [],
            'maxUploadFileSize' => GeneralUtility::getMaxUploadFileSize(),
            'varPath' => \TYPO3\CMS\Core\Core\Environment::getVarPath(),
            'publicPath' => \TYPO3\CMS\Core\Core\Environment::getPublicPath(),
            'projectPath' => \TYPO3\CMS\Core\Core\Environment::getProjectPath(),
        ];
    }
}
