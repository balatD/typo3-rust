<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\TypoScript;

use PHPUnit\Framework\Attributes\DataProvider;
use PHPUnit\Framework\Attributes\Test;
use TYPO3\CMS\Core\Context\Context;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Http\ServerRequest;
use TYPO3\CMS\Core\Information\Typo3Version;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\Core\Site\Entity\NullSite;
use TYPO3\CMS\Core\Site\Entity\Site;
use TYPO3\CMS\Core\Site\Entity\SiteInterface;
use TYPO3\CMS\Core\Site\Set\SetRegistry;
use TYPO3\CMS\Core\Site\SiteFinder;
use TYPO3\CMS\Core\Tests\Functional\SiteHandling\SiteBasedTestTrait;
use TYPO3\CMS\Core\TypoScript\FrontendTypoScriptFactory;
use TYPO3\CMS\Core\TypoScript\IncludeTree\IncludeNode\ConditionInclude;
use TYPO3\CMS\Core\TypoScript\IncludeTree\SysTemplateRepository;
use TYPO3\CMS\Core\TypoScript\IncludeTree\Visitor\IncludeTreeConditionMatcherVisitor;
use TYPO3\CMS\Core\TypoScript\Tokenizer\Token\Token;
use TYPO3\CMS\Core\TypoScript\Tokenizer\Token\TokenType;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

/**
 * Records FrontendTypoScriptFactory results for the Rust port.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/typoscript/oracle/FrontendTypoScriptOracleTest.php
 */
final class FrontendTypoScriptOracleTest extends FunctionalTestCase
{
    use SiteBasedTestTrait;

    protected const LANGUAGE_PRESETS = [
        'EN' => ['id' => 0, 'title' => 'English', 'locale' => 'en_US.UTF8'],
    ];

    protected array $coreExtensionsToLoad = ['fluid_styled_content', 'felogin', 'seo', 'form', 'indexed_search', 'theme_camino'];
    protected array $testExtensionsToLoad = ['crates/typoscript/oracle/Extensions/rust_oracle_typoscript'];

    private static array $environment = [];
    private static array $scenarios = [];

    public static function scenarios(): \Generator
    {
        $upstream = 'typo3/sysext/core/Tests/Functional/TypoScript/IncludeTree/Fixtures/SysTemplate/';
        foreach (['singleRootTemplate', 'twoTemplatesOnPage', 'basedOnSimple', 'basedOnAfterIncludeStatic', 'basedOnBeforeIncludeStatic'] as $fixture) {
            yield 'upstream ' . $fixture => [[$upstream . $fixture . '.csv'], 1, null, '0', []];
        }
        foreach (['twoPagesTwoTemplates', 'twoPagesTwoTemplatesBothClear', 'twoPagesTwoTemplatesNoClearForConstants', 'twoPagesTwoTemplatesNoClearForSetup', 'twoPagesTwoTemplatesOneDeleted', 'twoPagesTwoTemplatesOneHidden', 'twoPagesTwoTemplatesOneTimedOut'] as $fixture) {
            yield 'upstream ' . $fixture => [[$upstream . $fixture . '.csv'], 2, null, '0', []];
        }
        yield 'upstream singleRootTemplate with globals' => [[$upstream . 'singleRootTemplate.csv'], 1, null, '0', [
            'defaultTypoScript_constants' => 'bar = barValue',
            'defaultTypoScript_setup' => "page = PAGE\npage.5 = TEXT",
        ]];

        $own = 'crates/typoscript/oracle/Fixtures/';
        foreach ([1, 2, 3] as $page) {
            yield 'static includes on page ' . $page => [[$own . 'pages.csv', $own . 'staticIncludes.csv'], $page, null, '0', []];
            yield 'static file modes on page ' . $page => [[$own . 'pages.csv', $own . 'staticFileModes.csv'], $page, null, '0', []];
        }
        yield 'static includes with sitemap type' => [[$own . 'pages.csv', $own . 'staticIncludes.csv'], 1, null, '1533906435', []];
        yield 'static includes with unknown type' => [[$own . 'pages.csv', $own . 'staticIncludes.csv'], 1, null, '42', []];
        yield 'invalid include_static_file' => [[$own . 'pages.csv', $own . 'invalidStatic.csv'], 1, null, '0', []];
        yield 'classic site with settings' => [[$own . 'pages.csv', $own . 'staticIncludes.csv'], 2, [
            'settings' => ['static' => ['constant' => 'fromSiteSettings'], 'site' => ['number' => 3, 'flag' => false]],
        ], '0', []];

        $sets = ['rust-oracle/typoscript', 'typo3/felogin', 'typo3/form', 'typo3/seo-sitemap', 'typo3/indexed-search'];
        foreach ([1, 3] as $page) {
            yield 'site sets on page ' . $page => [[$own . 'pages.csv'], $page, [
                'dependencies' => $sets,
                'settings' => ['oracle' => ['fromSet' => 'fromSiteSettings']],
            ], '0', []];
        }
        yield 'site sets json type' => [[$own . 'pages.csv'], 1, ['dependencies' => $sets], '1533906435', []];
        yield 'site sets with sys_template below' => [[$own . 'pages.csv', $own . 'hybrid.csv'], 3, ['dependencies' => $sets], '0', []];
        yield 'site theme camino' => [[$own . 'pages.csv'], 1, ['dependencies' => ['typo3/theme-camino']], '0', []];
        yield 'site TypoScript files' => [[$own . 'pages.csv'], 2, [
            'files' => [
                'constants.typoscript' => 'siteFile.constant = fromSiteFile',
                'setup.typoscript' => "page = PAGE\npage.10 = TEXT\npage.10.value = {\$siteFile.constant}\n@import 'EXT:rust_oracle_typoscript/Configuration/TypoScript/Imports/main.typoscript'\n[tree.level == 1]\nlevelOne = 1\n[end]",
            ],
        ], '0', []];
    }

    #[DataProvider('scenarios')]
    #[Test]
    public function record(array $csvFiles, int $pageUid, ?array $siteConfiguration, string $type, array $frontendConfiguration): void
    {
        foreach ($csvFiles as $csvFile) {
            $this->importCSVDataSet(ORIGINAL_ROOT . $csvFile);
        }
        foreach ($frontendConfiguration as $key => $value) {
            $GLOBALS['TYPO3_CONF_VARS']['FE'][$key] = $value;
        }
        $site = new NullSite();
        if ($siteConfiguration !== null) {
            $files = $siteConfiguration['files'] ?? [];
            unset($siteConfiguration['files']);
            $this->writeSiteConfiguration(
                'oracle',
                array_merge($this->buildSiteConfiguration(1, 'https://website.local/'), $siteConfiguration),
                [$this->buildDefaultLanguageConfiguration('EN', '/')]
            );
            foreach ($files as $fileName => $content) {
                GeneralUtility::writeFile($this->instancePath . '/typo3conf/sites/oracle/' . $fileName, $content);
            }
            $site = $this->get(SiteFinder::class)->getSiteByPageId($pageUid);
        }

        $rootline = [];
        $uid = $pageUid;
        $pages = $this->get(ConnectionPool::class)->getConnectionForTable('pages');
        while ($uid > 0 && $page = $pages->select(['*'], 'pages', ['uid' => $uid])->fetchAssociative()) {
            $rootline[] = $page;
            $uid = (int)$page['pid'];
        }
        $rows = $this->get(SysTemplateRepository::class)->getSysTemplateRowsByRootline($rootline);
        $basedOnQuery = $this->get(ConnectionPool::class)->getQueryBuilderForTable('sys_template');
        $basedOnRows = $basedOnQuery->select('*')->from('sys_template')->executeQuery()->fetchAllAssociative();

        $variables = [
            'request' => (new ServerRequest('https://website.local/'))->withAttribute('site', $site),
            'pageId' => $pageUid,
            'page' => $rootline[0],
            'fullRootLine' => $rootline,
            'localRootLine' => array_reverse($rootline),
            'site' => $site,
            'siteLanguage' => $site->getDefaultLanguage(),
        ];

        $result = [
            'rootline' => array_map(intval(...), array_column($rootline, 'uid')),
            'accessTime' => $GLOBALS['SIM_ACCESS_TIME'],
            'database' => [
                'pages' => $this->allRows('pages'),
                'sys_template' => $this->allRows('sys_template'),
            ],
            'rows' => array_map(self::row(...), $rows),
            'basedOn' => array_map(self::row(...), $basedOnRows),
            'site' => $site instanceof Site ? $this->site($site) : null,
            'type' => $type,
            'frontend' => $this->frontendConfiguration(),
            'conditions' => $this->conditions($site, $variables['request']),
        ];
        try {
            $factory = $this->get(FrontendTypoScriptFactory::class);
            $typoScript = $factory->createSettingsAndSetupConditions($site, $rows, $variables, null);
            $typoScript = $factory->createSetupConfigOrFullSetup(true, $typoScript, $site, $rows, $variables, $type, null, null);
            $expressions = array_keys($typoScript->getSettingsConditionList() + $typoScript->getSetupConditionList());
            $result['evaluations'] = $this->evaluations($expressions, $variables);
            $result['flatSettings'] = self::pairs($typoScript->getFlatSettings());
            $result['settingsConditions'] = self::pairs($typoScript->getSettingsConditionList());
            $result['setupConditions'] = self::pairs($typoScript->getSetupConditionList());
            $result['setup'] = self::pairs($typoScript->getSetupArray());
            $result['config'] = self::pairs($typoScript->getConfigArray());
            $result['page'] = $typoScript->hasPage() ? self::pairs($typoScript->getPageArray()) : null;
        } catch (\Throwable $e) {
            $result['evaluations'] = [];
            $result['error'] = $e->getCode();
        }
        self::$scenarios[$this->dataName()] = $result;
        self::$environment = $this->environment();
        self::assertTrue(true);
    }

    public static function tearDownAfterClass(): void
    {
        parent::tearDownAfterClass();
        $json = json_encode(
            ['environment' => self::$environment, 'scenarios' => self::$scenarios],
            JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR
        );
        file_put_contents(__DIR__ . '/../tests/fixtures/frontend-oracle.json', self::normalizePaths($json) . "\n");
    }

    private static function normalizePaths(string $json): string
    {
        $root = rtrim(ORIGINAL_ROOT, '/');
        return str_replace([Environment::getProjectPath(), $root], ['/instance', '/repository'], $json);
    }

    /**
     * Raw verdicts as the matcher sees them, before [else] negation.
     */
    private function evaluations(array $expressions, array $variables): array
    {
        $matcher = $this->get(IncludeTreeConditionMatcherVisitor::class);
        $matcher->initializeExpressionMatcherWithVariables($variables);
        $evaluations = [];
        foreach ($expressions as $expression) {
            $include = new ConditionInclude();
            $include->setConditionToken(new Token(TokenType::T_VALUE, (string)$expression));
            $matcher->visitBeforeChildren($include, 0);
            $evaluations[] = [(string)$expression, $include->getConditionVerdict()];
        }
        return $evaluations;
    }

    /**
     * What the Rust condition matcher needs beyond the database rows: environment, context
     * aspects, request headers and the site configuration.
     */
    private function conditions(SiteInterface $site, ServerRequest $request): array
    {
        $context = $this->get(Context::class);
        $user = static fn(string $name): array => [
            'id' => $context->getAspect($name)->get('id'),
            'username' => $context->getAspect($name)->get('username'),
            'isLoggedIn' => $context->getAspect($name)->get('isLoggedIn'),
            'isAdmin' => $context->getAspect($name)->get('isAdmin'),
            'groupIds' => self::encode($context->getAspect($name)->get('groupIds')),
            'groupNames' => self::encode($context->getAspect($name)->get('groupNames')),
            'isUserOrGroupSet' => $context->getAspect($name)->isUserOrGroupSet(),
        ];
        $date = $context->getAspect('date')->getDateTime();
        $language = $context->getAspect('language');
        $visibility = $context->getAspect('visibility');
        return [
            'environment' => [
                'applicationContext' => (string)Environment::getContext(),
                'version' => (new Typo3Version())->getVersion(),
                'branch' => (new Typo3Version())->getBranch(),
                'devIPmask' => (string)($GLOBALS['TYPO3_CONF_VARS']['SYS']['devIPmask'] ?? ''),
                'features' => self::encode($GLOBALS['TYPO3_CONF_VARS']['SYS']['features'] ?? []),
                'env' => self::encode(getenv()),
                'context' => [
                    'date' => ['timestamp' => $date->getTimestamp(), 'timezone' => $date->getTimezone()->getName()],
                    'visibility' => [
                        $visibility->includeHiddenPages(),
                        $visibility->includeHiddenContent(),
                        $visibility->includeDeletedRecords(),
                        $visibility->includeScheduledRecords(),
                    ],
                    'frontendUser' => $user('frontend.user'),
                    'backendUser' => $user('backend.user'),
                    'workspace' => $context->getAspect('workspace')->get('id'),
                    'language' => [
                        'id' => $language->getId(),
                        'contentId' => $language->getContentId(),
                        'overlayType' => $language->getOverlayType(),
                        'fallbackChain' => self::encode($language->getFallbackChain()),
                    ],
                ],
            ],
            'packages' => array_keys($this->get(PackageManager::class)->getActivePackages()),
            'headers' => self::encode($request->getHeaders()),
            'site' => $site instanceof Site ? [
                'identifier' => $site->getIdentifier(),
                'rootPageId' => $site->getRootPageId(),
                'configuration' => self::encode($site->getRawConfiguration()),
            ] : null,
        ];
    }

    /**
     * PHP values with their types, as the Rust condition oracle encodes them.
     */
    private static function encode(mixed $value): array
    {
        return match (true) {
            $value === null => ['null'],
            is_bool($value) => ['bool', $value],
            is_int($value) => ['int', $value],
            is_float($value) => ['float', var_export($value, true)],
            is_string($value) => ['string', $value],
            is_array($value) => ['array', array_map(
                static fn($key): array => [$key, self::encode($value[$key])],
                array_keys($value)
            )],
        };
    }

    private function site(Site $site): array
    {
        $sets = [];
        foreach ($this->get(SetRegistry::class)->getSets(...$site->getSets()) as $set) {
            $sets[] = ['name' => $set->name, 'typoscript' => $set->typoscript];
        }
        $settings = [];
        foreach ($site->getSettings()->getAllFlat() as $name => $value) {
            $settings[] = [(string)$name, (string)$value];
        }
        return [
            'identifier' => $site->getIdentifier(),
            'websiteTitle' => $site->getConfiguration()['websiteTitle'] ?? '',
            'isTypoScriptRoot' => $site->isTypoScriptRoot(),
            'sets' => $sets,
            'settingsEmpty' => $site->getSettings()->isEmpty(),
            'settings' => $settings,
            'constants' => $site->getTypoScript()?->constants,
            'setup' => $site->getTypoScript()?->setup,
        ];
    }

    private function frontendConfiguration(): array
    {
        $fe = $GLOBALS['TYPO3_CONF_VARS']['FE'];
        return [
            'defaultTypoScript_constants' => (string)($fe['defaultTypoScript_constants'] ?? ''),
            'defaultTypoScript_setup' => (string)($fe['defaultTypoScript_setup'] ?? ''),
            'defaultTypoScript_constants.' => self::pairs($fe['defaultTypoScript_constants.'] ?? []),
            'defaultTypoScript_setup.' => self::pairs($fe['defaultTypoScript_setup.'] ?? []),
            'contentRenderingTemplates' => array_values($fe['contentRenderingTemplates'] ?? []),
        ];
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
        $schema = $this->get(ConnectionPool::class)->getConnectionForTable('pages')
            ->executeQuery("SELECT sql FROM sqlite_master WHERE type = 'table' AND name IN ('pages', 'sys_template')")
            ->fetchFirstColumn();
        return [
            'schema' => $schema,
            'tca' => [
                'pages' => ['ctrl' => $GLOBALS['TCA']['pages']['ctrl']],
                'sys_template' => ['ctrl' => $GLOBALS['TCA']['sys_template']['ctrl']],
            ],
            'projectPath' => Environment::getProjectPath(),
            'publicPath' => Environment::getPublicPath(),
            'fileDenyPattern' => $GLOBALS['TYPO3_CONF_VARS']['BE']['fileDenyPattern'] ?? null,
            'packages' => $packages,
        ];
    }

    private function allRows(string $table): array
    {
        $queryBuilder = $this->get(ConnectionPool::class)->getQueryBuilderForTable($table);
        $queryBuilder->getRestrictions()->removeAll();
        return $queryBuilder->select('*')->from($table)->orderBy('uid')->executeQuery()->fetchAllAssociative();
    }

    private static function row(array $row): array
    {
        return [
            'uid' => (int)$row['uid'],
            'pid' => (int)$row['pid'],
            'title' => (string)$row['title'],
            'root' => (bool)$row['root'],
            'clear' => (int)$row['clear'],
            'constants' => $row['constants'],
            'config' => $row['config'],
            'includeStaticFile' => (string)$row['include_static_file'],
            'basedOn' => (string)$row['basedOn'],
            'includeStaticAfterBasedOn' => (bool)$row['includeStaticAfterBasedOn'],
            'staticFileMode' => (int)$row['static_file_mode'],
        ];
    }

    private static function pairs(array $array): array
    {
        $pairs = [];
        foreach ($array as $key => $value) {
            $pairs[] = [(string)$key, is_array($value) ? self::pairs($value) : $value];
        }
        return $pairs;
    }
}
