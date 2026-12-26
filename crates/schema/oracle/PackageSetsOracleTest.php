<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Schema;

use PHPUnit\Framework\Attributes\DataProvider;
use PHPUnit\Framework\Attributes\Test;
use TYPO3\CMS\Core\Cache\Backend\Typo3DatabaseBackend;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Database\Schema\SchemaMigrator;
use TYPO3\CMS\Core\Database\Schema\SqlReader;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

require_once __DIR__ . '/SchemaRecording.php';

/**
 * Records the database schema of package sets, each in an instance of its own: every system
 * extension with its requirements, all of them, the demo and the Camino instance. Then the update
 * of smaller sets to larger ones.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/schema/oracle/PackageSetsOracleTest.php
 */
final class PackageSetsOracleTest extends FunctionalTestCase
{
    use SchemaRecording;

    /** The testing framework always loads them. */
    private const BASE = ['core', 'backend', 'frontend', 'extbase', 'fluid'];
    private const DEMO = ['fluid_styled_content', 'felogin', 'rte_ckeditor', 'filelist', 'info', 'setup', 'belog', 'beuser', 'tstemplate', 'viewpage'];
    private const CAMINO = ['impexp', 'theme_camino', 'rte_ckeditor', 'filelist', 'filemetadata', 'info', 'setup', 'belog', 'beuser', 'tstemplate', 'viewpage'];

    private static string $set = '';
    /** Values used by several sets, by hash. */
    private static array $pool = [];
    private static array $sets = [];
    private static array $updates = [];

    protected static function getInstanceIdentifier(): string
    {
        return substr(sha1(self::class . self::$set), 0, 7);
    }

    protected function setUp(): void
    {
        [self::$set, $this->coreExtensionsToLoad, $this->testExtensionsToLoad, $configuration] = $this->providedData();
        $this->configurationToUseInTestInstance = array_replace_recursive([
            'SYS' => ['caching' => ['cacheConfigurations' => [
                'hash' => ['backend' => Typo3DatabaseBackend::class],
                'pages' => ['backend' => Typo3DatabaseBackend::class],
                'rootline' => ['backend' => Typo3DatabaseBackend::class],
            ]]],
        ], $configuration);
        // Every set is the first test of its instance
        \Closure::bind(static function (): void {
            self::$currentTestCaseClass = '';
        }, null, FunctionalTestCase::class)();
        parent::setUp();
    }

    private static function requirements(string $extension): array
    {
        $extensions = [];
        $composer = json_decode(file_get_contents(self::systemExtensions() . $extension . '/composer.json'), true);
        foreach (array_keys($composer['require']) as $package) {
            $required = str_replace(['typo3/cms-', '-'], ['', '_'], $package);
            if (str_starts_with($package, 'typo3/cms-') && !in_array($required, self::BASE, true)) {
                array_push($extensions, ...self::requirements($required), ...[$required]);
            }
        }
        return array_values(array_unique($extensions));
    }

    private static function systemExtensions(): string
    {
        return dirname(__DIR__, 3) . '/typo3/sysext/';
    }

    public static function sets(): array
    {
        $sets = ['base' => ['base', [], [], []]];
        $all = array_values(array_diff(array_map(basename(...), glob(self::systemExtensions() . '*', GLOB_ONLYDIR)), self::BASE));
        foreach ($all as $extension) {
            $sets[$extension] = [$extension, [...self::requirements($extension), $extension], [], []];
        }
        $sets['demo'] = ['demo', self::DEMO, ['crates/server/demo/Extensions/rust_demo'], []];
        $sets['camino'] = ['camino', self::CAMINO, [], []];
        $sets['fulltext'] = ['fulltext', ['indexed_search'], [], ['EXTENSIONS' => ['indexed_search' => ['useMysqlFulltext' => '1']]]];
        $sets['all'] = ['all', $all, [], []];
        return $sets;
    }

    private static function pool(mixed $value): string
    {
        $hash = substr(md5(serialize($value)), 0, 12);
        self::$pool[$hash] = $value;
        return $hash;
    }

    private function tca(): array
    {
        $tca = [];
        foreach ($GLOBALS['TCA'] as $table => $configuration) {
            $columns = array_map(self::pool(...), $configuration['columns'] ?? []);
            unset($configuration['columns']);
            $tca[$table] = ['columns' => (object)$columns, 'other' => self::pool($configuration)];
        }
        return $tca;
    }

    #[Test]
    #[DataProvider('sets')]
    public function recordSet(string $name): void
    {
        $root = rtrim(ORIGINAL_ROOT, '/') . '/';
        $packages = [];
        foreach ($this->get(PackageManager::class)->getActivePackages() as $package) {
            $path = realpath($package->getPackagePath()) . '/';
            if (!str_contains($path, '/testing-framework/')) {
                $packages[$package->getPackageKey()] = str_replace($root, '', $path);
            }
        }
        $statements = $this->statements($this->get(SqlReader::class)->getTablesDefinitionString());
        if (!$this->isSqlite()) {
            $this->recordSetOnServer($name, $statements);
            return;
        }
        $schema = $this->storedSchema();
        self::$sets[$name] = [
            'packages' => $packages,
            'confVars' => [
                'SYS' => ['caching' => ['cacheConfigurations' => $GLOBALS['TYPO3_CONF_VARS']['SYS']['caching']['cacheConfigurations']]],
                'EXTENSIONS' => ['indexed_search' => $GLOBALS['TYPO3_CONF_VARS']['EXTENSIONS']['indexed_search'] ?? []],
            ],
            'tca' => $this->tca(),
            'statements' => array_map(self::pool(...), array_values($statements)),
            'schema' => array_map(self::pool(...), $schema),
        ];
        $from = match ($name) {
            'base' => [],
            'all' => array_diff(array_keys(self::$sets), ['all']),
            default => ['base'],
        };
        foreach ($from as $smaller) {
            $this->replaceSchema(array_map(static fn(string $hash): array => self::$pool[$hash], self::$sets[$smaller]['schema']));
            $migrator = $this->get(SchemaMigrator::class);
            $differences = $this->differences($migrator, $statements);
            $errors = array_filter($migrator->install($statements, true));
            self::$updates[] = [
                'from' => $smaller,
                'to' => $name,
                'differences' => $differences,
                'errors' => (object)$errors,
                'schema' => array_map(self::pool(...), $this->storedSchema()),
            ];
        }
        self::assertNotEmpty($schema);
        if ($name === 'all') {
            $this->write('package-sets.json', ['pool' => self::$pool, 'sets' => self::$sets, 'updates' => self::$updates]);
        }
    }

    /**
     * On MariaDB, MySQL and PostgreSQL: the statements that create the database of the set, what
     * the server stores then, and the updates from smaller sets with the statements the original
     * runs and the ones it only suggests. Packages and TCA are those of the SQLite recording.
     */
    private function recordSetOnServer(string $name, array $statements): void
    {
        $pooled = static fn(array $values): array => array_map(self::pool(...), $values);
        $this->replaceSchema([]);
        $migrator = $this->get(SchemaMigrator::class);
        $executed = self::pairs($migrator->install($statements));
        self::$sets[$name] = ['name' => $name, 'statements' => $pooled($executed), 'schema' => $pooled($this->storedSchema()), 'differences' => $this->differences($migrator, $statements)];
        $from = match ($name) {
            'base' => [],
            'all' => array_diff(array_keys(self::$sets), ['all']),
            default => ['base'],
        };
        foreach ($from as $smaller) {
            $create = array_map(static fn(string $hash): string => self::$pool[$hash][0], self::$sets[$smaller]['statements']);
            $this->replaceSchema($create);
            $migrator = $this->get(SchemaMigrator::class);
            self::$updates[] = [
                'from' => $smaller,
                'to' => $name,
                'differences' => $this->differences($migrator, $statements),
                'suggestions' => [
                    $migrator->getUpdateSuggestions($statements)[ConnectionPool::DEFAULT_CONNECTION_NAME],
                    $migrator->getUpdateSuggestions($statements, true)[ConnectionPool::DEFAULT_CONNECTION_NAME],
                ],
                'statements' => self::pairs($migrator->install($statements, true)),
                'schema' => $pooled($this->storedSchema()),
            ];
        }
        self::assertNotEmpty($executed);
        if ($name === 'all') {
            $this->write('package-sets.json', ['pool' => self::$pool, 'sets' => array_values(self::$sets), 'updates' => self::$updates]);
        }
    }
}
