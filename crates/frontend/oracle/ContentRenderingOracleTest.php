<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Frontend;

use PHPUnit\Framework\Attributes\DataProvider;
use PHPUnit\Framework\Attributes\Test;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\Core\Tests\Functional\SiteHandling\SiteBasedTestTrait;
use TYPO3\TestingFramework\Core\Functional\Framework\Frontend\InternalRequest;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

/**
 * Records complete frontend responses of a site with the `typo3/fluid-styled-content` set
 * and a PAGEVIEW sitepackage: menus, language menu, breadcrumb, typolinks and content
 * elements of all types without images, in English and German with fallbacks.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/frontend/oracle/ContentRenderingOracleTest.php
 */
final class ContentRenderingOracleTest extends FunctionalTestCase
{
    use SiteBasedTestTrait;

    protected const LANGUAGE_PRESETS = [
        'EN' => ['id' => 0, 'title' => 'English', 'locale' => 'en_US.UTF8'],
        'DE' => ['id' => 1, 'title' => 'Deutsch', 'locale' => 'de_DE.UTF8'],
        'FR' => ['id' => 2, 'title' => 'French', 'locale' => 'fr_FR.UTF8'],
    ];

    protected array $coreExtensionsToLoad = ['fluid_styled_content'];
    protected array $testExtensionsToLoad = [
        'crates/frontend/oracle/Extensions/rust_oracle_content',
    ];

    private static array $environment = [];
    private static array $scenarios = [];

    public static function scenarios(): \Generator
    {
        $base = 'https://website.local';
        foreach ([
            'home' => '/',
            'content elements' => '/content',
            'child page' => '/content/child',
            'menu elements' => '/menus',
            'rich text' => '/rich-text',
            'access restrictions' => '/access',
            'two columns' => '/two-columns',
            'german home' => '/de/',
            'german content elements' => '/de/inhalt',
            'german menu elements' => '/de/menues',
            'german rich text with fallback' => '/de/fliesstext',
            'german page without translation' => '/de/two-columns',
            'french strict' => '/fr/',
        ] as $name => $path) {
            yield $name => [$base . $path];
        }
    }

    #[DataProvider('scenarios')]
    #[Test]
    public function record(string $url): void
    {
        $this->importCSVDataSet(__DIR__ . '/ContentFixtures/content.csv');
        $this->importCSVDataSet(__DIR__ . '/ContentFixtures/flexform.csv');
        $this->writeSiteConfiguration(
            'oracle',
            $this->buildSiteConfiguration(1, 'https://website.local/'),
            [
                $this->buildDefaultLanguageConfiguration('EN', '/'),
                $this->buildLanguageConfiguration('DE', '/de/', ['EN']),
                $this->buildLanguageConfiguration('FR', '/fr/', [], 'strict'),
            ],
            [],
            ['rust-oracle/content'],
        );

        $response = $this->executeFrontendSubRequest(new InternalRequest($url));

        self::$scenarios[$this->dataName()] = [
            'url' => $url,
            'execTime' => $GLOBALS['EXEC_TIME'],
            'simAccessTime' => $GLOBALS['SIM_ACCESS_TIME'],
            'database' => $this->databaseContents(),
            'sites' => $this->siteFiles(),
            'response' => [
                'status' => $response->getStatusCode(),
                'headers' => $response->getHeaders(),
                'body' => (string)$response->getBody(),
            ],
        ];
        self::$environment = $this->environment();
        self::assertTrue(true);
    }

    public static function tearDownAfterClass(): void
    {
        parent::tearDownAfterClass();
        $json = json_encode(
            ['environment' => self::$environment, 'scenarios' => self::$scenarios],
            JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PARTIAL_OUTPUT_ON_ERROR
        );
        $root = rtrim(ORIGINAL_ROOT, '/');
        $json = str_replace([Environment::getProjectPath(), $root], ['/instance', '/repository'], $json);
        file_put_contents(__DIR__ . '/../tests/fixtures/content-rendering.json', $json . "\n");
    }

    /**
     * All non-empty tables without restrictions; cache tables are left out.
     */
    private function databaseContents(): array
    {
        $connection = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
        $contents = [];
        foreach ($connection->createSchemaManager()->listTableNames() as $table) {
            if (str_starts_with($table, 'cache_')) {
                continue;
            }
            $queryBuilder = $connection->createQueryBuilder();
            $queryBuilder->getRestrictions()->removeAll();
            $rows = $queryBuilder->select('*')->from($table)->executeQuery()->fetchAllAssociative();
            if ($rows !== []) {
                $contents[$table] = $rows;
            }
        }
        return $contents;
    }

    private function siteFiles(): array
    {
        $files = [];
        $path = $this->instancePath . '/typo3conf/sites/';
        $iterator = new \RecursiveIteratorIterator(new \RecursiveDirectoryIterator($path, \FilesystemIterator::SKIP_DOTS));
        foreach ($iterator as $file) {
            $files[substr($file->getPathname(), strlen($path))] = file_get_contents($file->getPathname());
        }
        ksort($files);
        return $files;
    }

    private function environment(): array
    {
        $packages = [];
        foreach ($this->get(PackageManager::class)->getActivePackages() as $package) {
            $packages[] = [
                'key' => $package->getPackageKey(),
                'composerName' => $package->getValueFromComposerManifest('name'),
                'path' => $package->getPackagePath(),
                'realPath' => realpath($package->getPackagePath()) . '/',
            ];
        }
        $schema = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME)
            ->executeQuery("SELECT sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'cache_%' AND name NOT LIKE 'sqlite_%'")
            ->fetchFirstColumn();
        return [
            'projectPath' => Environment::getProjectPath(),
            'publicPath' => Environment::getPublicPath(),
            'context' => (string)Environment::getContext(),
            'packages' => $packages,
            'schema' => $schema,
            'tca' => $GLOBALS['TCA'],
            'confVars' => [
                'FE' => $GLOBALS['TYPO3_CONF_VARS']['FE'],
                'SYS' => $GLOBALS['TYPO3_CONF_VARS']['SYS'],
            ],
        ];
    }
}
