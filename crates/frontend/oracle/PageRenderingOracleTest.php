<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Frontend;

use PHPUnit\Framework\Attributes\DataProvider;
use PHPUnit\Framework\Attributes\Test;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Http\MiddlewareStackResolver;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\Core\Tests\Functional\SiteHandling\SiteBasedTestTrait;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\TestingFramework\Core\Functional\Framework\Frontend\InternalRequest;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

/**
 * Records complete frontend responses with everything needed to reproduce them: the
 * target of the Rust request pipeline.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/frontend/oracle/PageRenderingOracleTest.php
 */
final class PageRenderingOracleTest extends FunctionalTestCase
{
    use SiteBasedTestTrait;

    protected const LANGUAGE_PRESETS = [
        'EN' => ['id' => 0, 'title' => 'English', 'locale' => 'en_US.UTF8'],
        'DE' => ['id' => 1, 'title' => 'Deutsch', 'locale' => 'de_DE.UTF8'],
        'FR' => ['id' => 2, 'title' => 'French', 'locale' => 'fr_FR.UTF8'],
    ];

    protected array $coreExtensionsToLoad = ['fluid_styled_content'];
    protected array $testExtensionsToLoad = [
        'crates/frontend/oracle/Extensions/rust_oracle_page',
        'crates/typoscript/oracle/Extensions/rust_oracle_typoscript',
    ];

    /**
     * Modification time of the fixture extension's files, which asset URLs carry.
     */
    private const MTIME = 1700000000;

    private static array $environment = [];
    private static array $scenarios = [];

    public static function scenarios(): \Generator
    {
        $hello = 'EXT:rust_oracle_page/Configuration/TypoScript/hello.typoscript';
        $full = 'EXT:rust_oracle_page/Configuration/TypoScript/full.typoscript';
        $types = 'EXT:rust_oracle_page/Configuration/TypoScript/types.typoscript';
        $noHeader = 'EXT:rust_oracle_page/Configuration/TypoScript/noheader.typoscript';
        $absRef = 'EXT:rust_oracle_page/Configuration/TypoScript/absref.typoscript';
        $extra = 'EXT:rust_oracle_page/Configuration/TypoScript/extra.typoscript';
        $conditions = 'EXT:rust_oracle_page/Configuration/TypoScript/conditions.typoscript';
        $uncached = 'EXT:rust_oracle_page/Configuration/TypoScript/uncached.typoscript';
        yield 'hello world' => [[$hello], [], 'https://website.local/'];
        yield 'full root' => [[$full], [], 'https://website.local/'];
        yield 'full subpage' => [[$full], [], 'https://website.local/sub'];
        yield 'full subpage german' => [[$full], [], 'https://website.local/de/sub'];
        yield 'full hidden page' => [[$full], [], 'https://website.local/hidden'];
        yield 'full unknown page' => [[$full], [], 'https://website.local/does-not-exist'];
        yield 'full page id parameter' => [[$full], [], 'https://website.local/?id=2'];
        yield 'site set without sys_template' => [[], ['rust-oracle/typoscript'], 'https://website.local/'];
        yield 'shortcut redirect' => [[$full], [], 'https://website.local/shortcut'];
        yield 'shortcut to first subpage' => [[$full], [], 'https://website.local/first'];
        yield 'shortcut by id parameter' => [[$full], [], 'https://website.local/?id=5'];
        yield 'sysfolder' => [[$full], [], 'https://website.local/folder'];
        yield 'access restricted page' => [[$full], [], 'https://website.local/restricted'];
        yield 'typeNum page' => [[$full, $types], [], 'https://website.local/sub?type=98'];
        yield 'unconfigured typeNum' => [[$full, $types], [], 'https://website.local/sub?type=77'];
        yield 'disableAllHeaderCode' => [[$full, $noHeader], [], 'https://website.local/sub'];
        yield 'absRefPrefix' => [[$full, $absRef], [], 'https://website.local/'];
        yield 'more page settings' => [[$full, $extra], [], 'https://website.local/sub'];
        yield 'language fallback' => [[$full], [], 'https://website.local/de/'];
        yield 'second site' => [[$full], [], 'https://second.local/', ['second']];
        yield 'second site subpage' => [[$full], [], 'https://second.local/second-sub', ['second']];
        yield 'second site Fluid error handler' => [[$full], [], 'https://second.local/missing', ['second']];
        yield 'second site static route' => [[$full], [], 'https://second.local/robots.txt', ['second']];
        yield 'page of another site by id' => [[$full], [], 'https://website.local/?id=11', ['second']];
        yield 'unknown host' => [[$full], [], 'https://unknown.local/'];
        yield 'site set typeNum' => [[], ['rust-oracle/typoscript'], 'https://website.local/?type=1533906435'];
        yield 'TypoScript conditions' => [[$full, $conditions], [], 'https://website.local/sub'];
        yield 'TypoScript conditions german root' => [[$full, $conditions], [], 'https://website.local/de/'];
        yield 'uncached content objects' => [[$full, $uncached], [], 'https://website.local/sub'];
        yield 'cHash missing' => [[$full], [], 'https://website.local/sub?foo=bar'];
        yield 'cHash not needed' => [[$full], [], 'https://website.local/sub?cHash=0123'];
        yield 'base redirect to the default language' => [[$full], [], 'https://third.local/', ['third']];
        yield 'language base without trailing slash' => [[$full], [], 'https://third.local/de/', ['third']];
        yield 'disabled language' => [[$full], [], 'https://third.local/fr/', ['third']];
        yield 'third site page' => [[$full], [], 'https://third.local/en/third-sub', ['third']];
        yield 'subsection with access restriction' => [[$full], [], 'https://third.local/en/section/child', ['third']];
        yield 'mount point' => [[$full], [], 'https://third.local/en/mount', ['third']];
        yield 'mount point by id' => [[$full], [], 'https://third.local/?id=25', ['third']];
    }

    #[DataProvider('scenarios')]
    #[Test]
    public function record(array $typoScriptFiles, array $sets, string $url, array $additionalSites = []): void
    {
        $this->touchFixtureFiles();
        $this->importCSVDataSet(__DIR__ . '/PageFixtures/pages.csv');
        $this->writeSiteConfiguration(
            'oracle',
            $this->buildSiteConfiguration(1, 'https://website.local/'),
            [
                $this->buildDefaultLanguageConfiguration('EN', '/'),
                $this->buildLanguageConfiguration('DE', '/de/', ['EN']),
            ],
            [],
            $sets,
        );
        if ($typoScriptFiles !== []) {
            $this->setUpFrontendRootPage(1, $typoScriptFiles, ['title' => 'Oracle']);
        }
        GeneralUtility::rmdir($this->instancePath . '/typo3conf/sites/second', true);
        GeneralUtility::rmdir($this->instancePath . '/typo3conf/sites/third', true);
        if (in_array('second', $additionalSites, true)) {
            $this->writeSiteConfiguration(
                'second',
                $this->buildSiteConfiguration(10, 'https://second.local/') + [
                    'routes' => [
                        ['route' => 'robots.txt', 'type' => 'staticText', 'content' => "User-agent: *\nDisallow: /private/"],
                    ],
                ],
                [$this->buildDefaultLanguageConfiguration('EN', '/')],
                [
                    [
                        'errorCode' => 404,
                        'errorHandler' => 'Fluid',
                        'errorFluidTemplate' => 'EXT:rust_oracle_page/Resources/Private/Templates/Error.fluid.html',
                    ],
                ],
            );
            $this->setUpFrontendRootPage(10, ['EXT:rust_oracle_page/Configuration/TypoScript/second.typoscript'], ['title' => 'Second']);
        }
        if (in_array('third', $additionalSites, true)) {
            $this->writeSiteConfiguration(
                'third',
                $this->buildSiteConfiguration(20, 'https://third.local/'),
                [
                    $this->buildDefaultLanguageConfiguration('EN', '/en/'),
                    $this->buildLanguageConfiguration('DE', '/de', ['EN']),
                    ['enabled' => false] + $this->buildLanguageConfiguration('FR', '/fr/'),
                ],
            );
            $this->setUpFrontendRootPage(20, $typoScriptFiles, ['title' => 'Third']);
        }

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
        file_put_contents(__DIR__ . '/../tests/fixtures/page-rendering.json', $json . "\n");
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

    private function touchFixtureFiles(): void
    {
        $iterator = new \RecursiveIteratorIterator(new \RecursiveDirectoryIterator(__DIR__ . '/Extensions/rust_oracle_page', \FilesystemIterator::SKIP_DOTS));
        foreach ($iterator as $file) {
            touch($file->getPathname(), self::MTIME);
        }
        clearstatcache();
    }

    private function siteFiles(): array
    {
        $files = [];
        foreach (GeneralUtility::getAllFilesAndFoldersInPath([], $this->instancePath . '/typo3conf/sites/') as $file) {
            $files[substr($file, strlen($this->instancePath . '/typo3conf/sites/'))] = file_get_contents($file);
        }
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
            'mtime' => self::MTIME,
            'middlewares' => array_keys($this->get(MiddlewareStackResolver::class)->resolve('frontend')->getArrayCopy()),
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
