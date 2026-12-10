<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Routing;

use PHPUnit\Framework\Attributes\DataProvider;
use PHPUnit\Framework\Attributes\Test;
use Psr\Http\Message\ResponseInterface;
use Psr\Http\Message\ServerRequestInterface;
use Psr\Http\Server\RequestHandlerInterface;
use Psr\Log\NullLogger;
use TYPO3\CMS\Core\Cache\CacheManager;
use TYPO3\CMS\Core\Configuration\SiteConfiguration;
use TYPO3\CMS\Core\Context\Context;
use TYPO3\CMS\Core\Context\DateTimeAspect;
use TYPO3\CMS\Core\Context\LanguageAspect;
use TYPO3\CMS\Core\Context\UserAspect;
use TYPO3\CMS\Core\Context\VisibilityAspect;
use TYPO3\CMS\Core\Context\WorkspaceAspect;
use TYPO3\CMS\Core\Crypto\HashService;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Domain\DateTimeFactory;
use TYPO3\CMS\Core\ExpressionLanguage\Resolver;
use TYPO3\CMS\Core\Http\NormalizedParams;
use TYPO3\CMS\Core\Http\Response;
use TYPO3\CMS\Core\Http\ServerRequest;
use TYPO3\CMS\Core\Http\Uri;
use TYPO3\CMS\Core\Localization\LanguageServiceFactory;
use TYPO3\CMS\Core\Routing\PageArguments;
use TYPO3\CMS\Core\Routing\PageRouter;
use TYPO3\CMS\Core\Routing\SiteMatcher;
use TYPO3\CMS\Core\SingletonInterface;
use TYPO3\CMS\Core\Site\Entity\Site;
use TYPO3\CMS\Core\Site\SiteFinder;
use TYPO3\CMS\Core\Tests\Functional\SiteHandling\SiteBasedTestTrait;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\CMS\Frontend\Controller\ErrorController;
use TYPO3\CMS\Frontend\Middleware\PageArgumentValidator;
use TYPO3\CMS\Frontend\Page\CacheHashCalculator;
use TYPO3\CMS\Frontend\Page\CacheHashConfiguration;
use TYPO3\CMS\Frontend\Tests\Functional\SiteHandling\Framework\Builder\Builder;
use TYPO3\CMS\Frontend\Tests\Functional\SiteHandling\Framework\Builder\LanguageContext;
use TYPO3\CMS\Frontend\Tests\Functional\SiteHandling\Framework\Builder\TestSet;
use TYPO3\TestingFramework\Core\Functional\Framework\DataHandling\Scenario\DataHandlerFactory;
use TYPO3\TestingFramework\Core\Functional\Framework\DataHandling\Scenario\DataHandlerWriter;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

/**
 * Turns "page not found" into a response carrying the failure reason.
 */
readonly class OracleErrorController extends ErrorController implements SingletonInterface
{
    public function pageNotFoundAction(ServerRequestInterface $request, string $message, array $reasons = []): ResponseInterface
    {
        return new Response('php://temp', 404, ['X-Oracle-Reason' => (string)($reasons['code'] ?? '')]);
    }
}

/**
 * Records site matching, page routing, cHash validation and URI generation for the Rust port.
 *
 * Every request runs on fresh runtime and rootline caches with the context of the case set
 * on the Context singleton.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/routing/oracle/RoutingOracleTest.php
 */
final class RoutingOracleTest extends FunctionalTestCase
{
    use SiteBasedTestTrait;

    private const TIME = 1700000000;
    private const FIXTURES = 'typo3/sysext/frontend/Tests/Functional/SiteHandling/';
    private const ENHANCER_TESTS = ['EnhancerSiteRequest', 'EnhancerLinkGenerator'];

    protected const LANGUAGE_PRESETS = [
        'EN' => ['id' => 0, 'title' => 'English', 'locale' => 'en_US.UTF8'],
        'FR' => ['id' => 1, 'title' => 'French', 'locale' => 'fr_FR.UTF8'],
        'FR-CA' => ['id' => 2, 'title' => 'Franco-Canadian', 'locale' => 'fr_CA.UTF8'],
        'ES' => ['id' => 3, 'title' => 'Spanish', 'locale' => 'es_ES.UTF8'],
        'ZH-CN' => ['id' => 0, 'title' => 'Simplified Chinese', 'locale' => 'zh_CN.UTF-8'],
        'ZH' => ['id' => 4, 'title' => 'Simplified Chinese', 'locale' => 'zh_CN.UTF-8'],
        'DE' => ['id' => 1, 'title' => 'German', 'locale' => 'de_DE.UTF8'],
        'DE-CH' => ['id' => 2, 'title' => 'Swiss German', 'locale' => 'de_CH.UTF8'],
    ];

    protected array $configurationToUseInTestInstance = [
        'SYS' => [
            'encryptionKey' => '4408d27a916d51e624b69af3554f516dbab61037a9f7b9fd6f81b4d3bedeccb6',
        ],
        'FE' => [
            'cacheHash' => [
                'requireCacheHashPresenceParameters' => ['value', 'testing[value]', 'tx_testing_link[value]'],
                'excludedParameters' => ['L', 'tx_testing_link[excludedValue]'],
                'enforceValidation' => false,
            ],
            'debug' => false,
        ],
    ];

    protected array $coreExtensionsToLoad = ['workspaces'];

    private static array $environment = [];
    private static array $scenarios = [];
    private array $groups = [];
    private array $normalizedParams = [];
    private array $overrides = [];
    private array $overrideValues = [];

    public static function scenarios(): \Generator
    {
        yield 'slug' => [[self::FIXTURES . 'Fixtures/SlugScenario.yaml'], 'slugGroups'];
        yield 'mount points' => [[self::FIXTURES . 'Fixtures/MountPointScenario.yaml'], 'mountPointGroups'];
        foreach (['A', 'B', 'C', 'D', 'E', 'F', 'G', 'H'] as $scenario) {
            yield 'localized ' . $scenario => [[self::FIXTURES . 'LocalizedPageRendering/Fixtures/Scenario' . $scenario . '.yaml'], 'localizedGroups', $scenario];
        }
    }

    #[DataProvider('scenarios')]
    #[Test]
    public function record(array $yamlFiles, string $groups, string $variant = ''): void
    {
        GeneralUtility::setSingletonInstance(
            ErrorController::class,
            (new \ReflectionClass(OracleErrorController::class))->newInstanceWithoutConstructor()
        );
        $this->importCSVDataSet(ORIGINAL_ROOT . 'typo3/sysext/frontend/Tests/Functional/Fixtures/be_users.csv');
        $backendUser = $this->setUpBackendUser(1);
        $GLOBALS['LANG'] = $this->get(LanguageServiceFactory::class)->createFromUserPreferences($backendUser);
        foreach ($yamlFiles as $yamlFile) {
            $writer = DataHandlerWriter::withBackendUser($backendUser);
            $writer->invokeFactory(DataHandlerFactory::fromYamlFile(ORIGINAL_ROOT . $yamlFile));
            self::failIfArrayIsNotEmpty($writer->getErrors());
        }
        unset($GLOBALS['BE_USER']);
        $this->get(Context::class)->setAspect('backend.user', new UserAspect());
        self::$environment = $this->environment();
        $this->normalizedParams = $this->normalizedParams();
        $this->groups = [];
        $this->$groups($variant);
        self::$scenarios[$this->dataName()] = [
            'database' => ['pages' => $this->allRows('pages'), 'sys_refindex' => $this->allRows('sys_refindex')],
            'globals' => [
                'simExecTime' => self::TIME,
                'simAccessTime' => self::TIME - self::TIME % 60,
                'enableMountPids' => true,
            ],
            'normalizedParams' => $this->normalizedParams,
            'groups' => $this->groups,
        ];
        self::assertTrue(true);
    }

    public static function tearDownAfterClass(): void
    {
        parent::tearDownAfterClass();
        $flags = JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRESERVE_ZERO_FRACTION | JSON_THROW_ON_ERROR;
        $scenarios = [];
        foreach (self::$scenarios as $name => $scenario) {
            $groups = [];
            foreach ($scenario['groups'] as $group) {
                $cases = array_map(static fn(array $case): string => json_encode($case, $flags), $group['cases']);
                unset($group['cases']);
                $groups[] = substr(json_encode($group, $flags), 0, -1) . ', "cases": [' . "\n" . implode(",\n", $cases) . "\n]}";
            }
            unset($scenario['groups']);
            $scenarios[] = json_encode((string)$name, $flags) . ': ' . substr(json_encode($scenario, $flags), 0, -1)
                . ', "groups": [' . "\n" . implode(",\n", $groups) . "\n]}";
        }
        $json = '{"environment": ' . json_encode(self::$environment, $flags) . ",\n" . '"scenarios": {' . "\n"
            . implode(",\n", $scenarios) . "\n}}\n";
        file_put_contents(__DIR__ . '/../tests/fixtures/routing-oracle.json', $json);
    }

    private function slugGroups(): void
    {
        $parameterSets = [[], ['testing' => ['value' => '1']], ['foo' => 'bar', 'type' => '1'], ['cHash' => 'abc', 'excluded' => ['a' => 'b'], 'L' => '1'], ['id' => '5', 'empty' => '', 'list' => ['1', '2']], ['weird' => 'x y/z?&=#ü', 'n' => 5, 'deep' => ['a' => ['b' => '1', 'c' => []]], 'flag' => true]];
        $encodings = [
            'https://website.local/en-en/wel%63ome', 'https://website.local/en-en/%FF', 'https://website.local/en-en//welcome',
            'https://website.local/en-en/welcome/../features', 'https://website.local/EN-EN/welcome', 'https://website.local/en-en/welcome%2F',
            'https://website.local/en-en/%E7%AE%80-bienvenue', 'https://website.local/%E7%AE%80/%E7%AE%80-bienvenue', 'https://website.local/en-en/welcome%3Fx=1',
            'https://website.local/en-en/welcome?a[]=1&a[]=2&b[x][]=3', 'https://website.local/en-en/welcome?a=1&a=2&L=abc&type[]=1', 'https://website.local/en-en/welcome#fragment',
            'https://website.local/en-en/welcome?id=', 'https://website.local/en-en/welcome?id=0', 'https://website.local/en-en/welcome?id=1100abc',
            'https://website.local/index.php/en-en/welcome', 'https://website.local/index.phpx', 'http://website.local/en-en/welcome',
            'https://website.local:443/en-en/welcome', 'https://website.local:8443/en-en/welcome', 'https://user:pass@website.local/en-en/welcome',
        ];
        $this->group('website paths', [
            ['website-local', $this->buildSiteConfiguration(1000, 'https://website.local/'), [
                $this->buildDefaultLanguageConfiguration('EN', '/en-en/'),
                $this->buildLanguageConfiguration('FR', '/fr-fr/', ['EN']),
                $this->buildLanguageConfiguration('FR-CA', '/fr-ca/', ['FR', 'EN']),
                $this->buildLanguageConfiguration('ZH', '/简/', ['EN']),
            ]],
            ['blog-local', $this->buildSiteConfiguration(2000, 'https://blog.local/'), [
                $this->buildDefaultLanguageConfiguration('EN', '/'),
            ]],
            ['archive-local', $this->buildSiteConfiguration(3000, 'https://archive.local/'), [
                $this->buildDefaultLanguageConfiguration('EN', '/'),
                $this->buildLanguageConfiguration('FR', '/fr', ['EN'], 'free'),
                $this->buildLanguageConfiguration('FR-CA', '/fr-ca', ['FR', 'EN'], 'strict'),
            ]],
        ], $parameterSets, $encodings);
        $this->group('website domains', [
            ['website-local', $this->buildSiteConfiguration(1000, 'https://website.local/'), [
                $this->buildDefaultLanguageConfiguration('EN', 'https://website.us/'),
                $this->buildLanguageConfiguration('FR', 'https://website.fr/', ['EN']),
                $this->buildLanguageConfiguration('FR-CA', 'https://wäbsite.ca/', ['FR', 'EN']),
            ]],
            ['blog-local', $this->buildSiteConfiguration(2000, 'http://blog.local:8080/'), [
                $this->buildDefaultLanguageConfiguration('EN', '/'),
                $this->buildLanguageConfiguration('FR', 'http://blog.local:8080/fr/', ['EN']),
            ]],
        ], [[], ['testing' => ['value' => '1']]]);
        $this->group('chinese base', [
            ['website-local', $this->buildSiteConfiguration(1000, 'https://website.local/简/'), [
                $this->buildDefaultLanguageConfiguration('ZH-CN', '/'),
                $this->buildLanguageConfiguration('FR', '/fr/', ['EN']),
            ]],
        ], [[]]);
        $this->group('base variants', [
            ['website-local', [
                'rootPageId' => 1000,
                'base' => 'https://never.local/',
                'baseVariants' => [
                    ['base' => 'https://production.local/', 'condition' => 'applicationContext == "Production"'],
                    ['base' => 'https://broken.local/', 'condition' => 'this is ( not valid'],
                    ['base' => 'https://testing.local/', 'condition' => 'applicationContext matches "/^Testing/"'],
                ],
            ], [
                $this->buildDefaultLanguageConfiguration('EN', '/'),
                array_merge($this->buildLanguageConfiguration('FR', '/fr/', ['EN']), [
                    'baseVariants' => [['base' => 'https://fr.testing.local/', 'condition' => 'applicationContext == "Testing"']],
                ]),
                array_merge($this->buildLanguageConfiguration('FR-CA', '/fr-ca/', ['FR', 'EN']), ['enabled' => false]),
            ]],
            ['blog-local', $this->buildSiteConfiguration(2000, '/blog/'), [
                $this->buildDefaultLanguageConfiguration('EN', '/'),
            ]],
            ['blog-local-legacy', $this->buildSiteConfiguration(2000, 'blog.example.com'), [
                $this->buildDefaultLanguageConfiguration('EN', '/'),
            ]],
        ], [[]], ['https://example.com/blog/authors', 'https://blog.example.com/authors', 'https://testing.local/en/welcome']);
        $this->group('site matcher', [
            ['main', ['rootPageId' => 1000, 'base' => '/'], [
                0 => ['title' => 'English', 'languageId' => 0, 'base' => 'http://9-5.typo3.test/', 'locale' => 'en_US-UTF-8'],
                2 => ['title' => 'Deutsch', 'languageId' => 2, 'base' => 'http://de.9-5.typo3.test/', 'locale' => 'en_US-UTF-8'],
                1 => ['title' => 'Dansk', 'languageId' => 1, 'base' => 'http://9-5.typo3.test/da/', 'locale' => 'da_DK.UTF-8'],
            ]],
            ['second', ['rootPageId' => 2000, 'base' => '/'], [
                0 => ['title' => 'English', 'languageId' => 0, 'base' => '/en/', 'locale' => 'en_US-UTF-8'],
                1 => ['title' => 'Dansk', 'languageId' => 1, 'base' => '/da/', 'locale' => 'da_DK.UTF-8'],
            ]],
            ['1-main', ['rootPageId' => 3000, 'base' => 'https://example.org/'], [
                ['languageId' => 0, 'base' => 'https://example.org/', 'locale' => 'en-US'],
                ['languageId' => 2, 'base' => 'https://example.org/de/', 'locale' => 'de-DE'],
                ['languageId' => 1, 'base' => 'https://example.org/en', 'locale' => 'en-GB'],
            ]],
            ['2-da', ['rootPageId' => 7000, 'base' => 'https://example.org/'], [
                ['languageId' => 0, 'base' => 'https://example.org/da/', 'locale' => 'da-DK'],
            ]],
            ['3-fr', ['rootPageId' => 8000, 'base' => 'https://example.org/'], [
                ['languageId' => 0, 'base' => 'https://example.org/fr/', 'locale' => 'fr-FR'],
            ]],
        ], [], [
            'http://9-5.typo3.test/da/my-page/', 'http://9-5.typo3.test/da', 'https://9-5.typo3.test/da', 'http://de.9-5.typo3.test/da',
            'http://9-5.typo3.test/', 'http://www.example.com/', 'http://www.other-domain.com/da', 'http://www.other-domain.com/de',
            'https://example.org/page', 'https://example.org/', 'https://example.org/f', 'https://example.org/fr', 'https://example.org/friendly-page',
            'https://example.org/fr/', 'https://example.org/fr/page', 'https://example.org/de', 'https://example.org/deterministic', 'https://example.org/da',
            'https://example.org/daother', 'https://example.org/en', 'https://example.org/en/', 'https://example.org/en/engage', 'https://example.org/engage',
            'https://example.org/engage/', 'https://EXAMPLE.org/DA/', 'https://other.example.com/', '/', 'https://example.org/index.php?id=7000',
            'https://example.org/index.php/da/authors', 'https://example.org/da/?id=7100&L=0', 'https://example.org/?id=abc', 'https://example.org/?L=-1&id=1',
        ]);
        $this->cacheHashGroups();
        $this->enhancerGroups();
    }

    /**
     * cHash generation and validation with other cHash configurations, and the site resolution
     * by query parameters.
     */
    private function cacheHashGroups(): void
    {
        $sites = [
            ['website-local', $this->buildSiteConfiguration(1000, 'https://website.local/'), [
                $this->buildDefaultLanguageConfiguration('EN', '/'),
                $this->buildLanguageConfiguration('FR', '/fr/', ['EN']),
            ]],
            ['blog-local', $this->buildSiteConfiguration(2000, 'https://blog.local/'), [
                $this->buildDefaultLanguageConfiguration('EN', '/'),
            ]],
        ];
        $parameterSets = [
            ['testing' => ['value' => '1']],
            ['value' => '2', 'empty' => '', 'foo' => 'bar'],
            ['tx_testing_link' => ['value' => '3', 'excludedValue' => 'x'], 'cHash' => 'given'],
            ['foo' => ['bar' => '', 'baz' => '1'], 'L' => '1', 'type' => '5', 'no_cache' => '1'],
        ];
        $urls = [
            'https://website.local/welcome?testing[value]=1',
            'https://website.local/welcome?testing[value]=1&cHash=wrong',
            'https://website.local/welcome?cHash=unneeded',
            'https://website.local/welcome?foo=bar&cHash=unneeded',
            'https://website.local/welcome?value=2',
            'https://website.local/welcome?L=1&type=1',
            'https://website.local/welcome?empty=',
            'https://website.local/welcome?empty=&cHash=x',
            'https://website.local/fr/bienvenue?foo=bar',
            'https://website.local/?id=1100&testing[value]=1',
            'https://website.local/?id=1100&L=1&foo=bar',
            'https://website.local/?id=2100&L=0',
            'https://website.local/?id=2100&L=1',
            'https://website.local/?id=1100&L=7',
            'https://blog.local/?id=1100&L=1',
            'https://blog.local/authors?id=1100&L=0',
            'https://unknown.local/?id=1100&L=0',
            'https://unknown.local/?id=1100',
        ];
        $pages = [1000, 1100, 1200, 1210, 2100, 2110];
        $default = $GLOBALS['TYPO3_CONF_VARS']['FE']['cacheHash'];
        $legacy = [];
        foreach ([['id' => '1100', 'testing[value]' => '1'], ['id' => '1100', 'foo' => 'bar']] as $parameters) {
            $legacy[] = 'https://website.local/welcome?' . http_build_query(array_diff_key($parameters, ['id' => true])) . '&cHash='
                . GeneralUtility::makeInstance(CacheHashCalculator::class)->calculateLegacyCacheHash($parameters);
        }
        $configurations = [
            'cHash enforced' => [$default + ['excludedParametersIfEmpty' => ['empty', '^foo']], ['enforceValidation' => true], true],
            'cHash lenient' => [['cachedParametersWhiteList' => ['testing[value]', '^foo', '~ue'], 'excludeAllEmptyParameters' => true, 'fallbackToLegacyHash' => true], [], false],
            'cHash defaults' => [[], [], true],
            'cHash invalid configuration' => [['excludedParameters' => 'L'], [], true],
        ];
        foreach ($configurations as $name => [$cacheHash, $extra, $pageNotFound]) {
            $GLOBALS['TYPO3_CONF_VARS']['FE']['cacheHash'] = array_replace($cacheHash, $extra);
            $GLOBALS['TYPO3_CONF_VARS']['FE']['pageNotFoundOnCHashError'] = $pageNotFound;
            $this->group($name, $sites, $parameterSets, array_merge($urls, $legacy), [], $pages, false);
        }
        $GLOBALS['TYPO3_CONF_VARS']['FE']['cacheHash'] = $default;
        $GLOBALS['TYPO3_CONF_VARS']['FE']['pageNotFoundOnCHashError'] = true;
        $GLOBALS['TYPO3_CONF_VARS']['SYS']['features']['security.frontend.allowInsecureSiteResolutionByQueryParameters'] = true;
        $this->group('insecure site resolution', $sites, [[]], $urls, [], [1100], false);
        $GLOBALS['TYPO3_CONF_VARS']['SYS']['features']['security.frontend.allowInsecureSiteResolutionByQueryParameters'] = false;
        $this->group('invalid site', array_merge($sites, [
            ['broken-local', $this->buildSiteConfiguration(3000, 'ftp://archive.local/'), [$this->buildDefaultLanguageConfiguration('EN', '/')]],
        ]), [[]], ['https://website.local/?id=3100&L=0', 'https://archive.local/statistics'], [[3100, []], [3000, ['_language' => 0]]], [1100, 3000, 3100, 3110], false);
    }

    private function mountPointGroups(): void
    {
        $this->group('mount points', [
            ['main', $this->buildSiteConfiguration(1000, 'https://acme.com/'), [
                $this->buildDefaultLanguageConfiguration('EN', '/'),
                $this->buildLanguageConfiguration('FR', '/fr/', ['EN']),
                $this->buildLanguageConfiguration('FR-CA', '/fr-ca/', ['FR', 'EN']),
            ]],
            ['acme-canada', $this->buildSiteConfiguration(2000, 'https://acme.ca/'), [
                $this->buildDefaultLanguageConfiguration('EN', '/'),
                $this->buildLanguageConfiguration('FR', '/fr/', ['EN']),
                $this->buildLanguageConfiguration('FR-CA', '/fr-ca/', ['FR', 'EN']),
            ]],
            ['acme-us', $this->buildSiteConfiguration(3000, 'https://acme.us/'), [
                $this->buildDefaultLanguageConfiguration('EN', '/'),
                $this->buildLanguageConfiguration('ES', '/es/', ['ES']),
            ]],
            ['archive-acme-com', $this->buildSiteConfiguration(10000, 'https://archive.acme.com/'), [
                $this->buildDefaultLanguageConfiguration('EN', '/'),
                $this->buildLanguageConfiguration('FR', '/fr/', ['EN']),
                $this->buildLanguageConfiguration('FR-CA', '/fr-ca/', ['FR', 'EN']),
            ]],
        ], [[], ['testing' => ['value' => '1']]], [], [
            [10110, ['MP' => '10100-1340', '_language' => 0]],
            [10110, ['MP' => '10100-1340', '_language' => 1]],
            [10110, ['MP' => '10000-1400', '_language' => 1]],
            [10110, ['MP' => '10000-1400', '_language' => 2]],
            [10110, ['MP' => '1300-2300,10100-1340', '_language' => 0]],
            [10110, ['MP' => '10100-1340,1300-2300', '_language' => 0]],
            [10110, ['MP' => '10100-1340', '_language' => 3]],
            [10110, ['MP' => '1340', '_language' => 0]],
            [2310, ['MP' => '2310-2300']],
            [10100, ['MP' => '10100-1340', 'testing' => ['value' => '1']]],
        ]);
    }

    private function localizedGroups(string $scenario): void
    {
        $languages = [
            $this->buildDefaultLanguageConfiguration('EN', 'https://acme.com/en'),
            $this->buildLanguageConfiguration('DE', 'https://acme.com/de'),
        ];
        if ($scenario !== 'H') {
            $languages[] = $this->buildLanguageConfiguration('DE-CH', 'https://acme.com/de-ch', in_array($scenario, ['A', 'C'], true) ? ['DE'] : ['DE', 'EN']);
        }
        $this->group('localized ' . $scenario, [
            ['acme-com', $this->buildSiteConfiguration(1000, 'https://acme.com/'), $languages],
        ], [[]]);
        $GLOBALS['TYPO3_CONF_VARS']['FE']['hidePagesIfNotTranslatedByDefault'] = true;
        $this->group('localized ' . $scenario . ' hidden if not translated', [
            ['acme-com', $this->buildSiteConfiguration(1000, 'https://acme.com/'), $languages],
        ], [[]]);
        $GLOBALS['TYPO3_CONF_VARS']['FE']['hidePagesIfNotTranslatedByDefault'] = false;
    }

    /**
     * The test sets of the upstream enhancer tests, each resolved and generated.
     */
    private function enhancerGroups(): void
    {
        $sites = [
            ['acme-com', $this->buildSiteConfiguration(1000, 'https://acme.com/'), [
                $this->buildDefaultLanguageConfiguration('EN', 'https://acme.us/'),
                $this->buildLanguageConfiguration('FR', 'https://acme.fr/', ['EN']),
                $this->buildLanguageConfiguration('FR-CA', 'https://acme.ca/', ['FR', 'EN']),
            ]],
            ['archive-acme-com', $this->buildSiteConfiguration(3000, 'https://archive.acme.com/'), [
                $this->buildDefaultLanguageConfiguration('EN', '/'),
                $this->buildLanguageConfiguration('FR', 'https://archive.acme.com/fr/', ['EN']),
                $this->buildLanguageConfiguration('FR-CA', 'https://archive.acme.com/ca/', ['FR', 'EN']),
            ]],
        ];
        $this->writeSites($sites);
        $cases = [];
        $builder = Builder::create();
        $seen = [];
        foreach (self::ENHANCER_TESTS as $directory) {
            foreach (glob(ORIGINAL_ROOT . self::FIXTURES . $directory . '/*Test.php') as $file) {
                $class = 'TYPO3\\CMS\\Frontend\\Tests\\Functional\\SiteHandling\\' . $directory . '\\' . basename($file, '.php');
                foreach ((new \ReflectionClass($class))->getMethods(\ReflectionMethod::IS_PUBLIC | \ReflectionMethod::IS_STATIC) as $method) {
                    if (!$method->isStatic() || !str_ends_with($method->getName(), 'DataProvider') || $method->getNumberOfRequiredParameters() > 0) {
                        continue;
                    }
                    foreach ($method->invoke(null) as $arguments) {
                        $testSet = $arguments[0] ?? null;
                        if (!$testSet instanceof TestSet) {
                            continue;
                        }
                        $routeEnhancers = [];
                        try {
                            $pageType = $builder->compilePageTypeConfiguration($testSet);
                            $enhancer = $builder->compileEnhancerConfiguration($testSet);
                            $url = $builder->compileUrl($testSet);
                            $generateParameters = $builder->compileGenerateParameters($testSet);
                        } catch (\LogicException) {
                            continue;
                        }
                        if ($pageType !== []) {
                            $routeEnhancers['PageType'] = $pageType;
                        }
                        if ($enhancer !== []) {
                            $routeEnhancers['Enhancer'] = $enhancer;
                        }
                        parse_str(ltrim($generateParameters, '&'), $parameters);
                        $languageId = $testSet->getSingleApplicable(LanguageContext::class)?->getLanguageId() ?? 0;
                        $key = json_encode([$routeEnhancers, $url, $parameters, $languageId, $testSet->getTargetPageId()]);
                        if (isset($seen[$key])) {
                            continue;
                        }
                        $seen[$key] = true;
                        $overrides = ['acme-com' => $routeEnhancers, 'archive-acme-com' => $routeEnhancers];
                        $cases[] = ['match', $url, null, $overrides];
                        $cases[] = ['generate', $testSet->getTargetPageId(), $parameters + ['_language' => $languageId], '', 'url', null, $overrides, true];
                    }
                }
            }
        }
        foreach ($this->limitToPagesEnhancers() as $routeEnhancers) {
            $overrides = ['acme-com' => $routeEnhancers, 'archive-acme-com' => $routeEnhancers];
            foreach (['https://acme.us/welcome/enhance/100', 'https://acme.us/features/enhance/100', 'https://acme.fr/bienvenue/enhance/100', 'https://acme.us/divider/subpage-of-spacer/enhance/100', 'https://acme.us/welcome/enhance/100?testing[value]=5', 'https://acme.us/welcome/enhance/100?testing[other]=5&cHash=x'] as $url) {
                $cases[] = ['match', $url, null, $overrides];
            }
            foreach ([1100, 1200, 1460] as $pageId) {
                $cases[] = ['generate', $pageId, ['testing' => ['value' => '100'], '_language' => 0], '', 'url', null, $overrides];
            }
        }
        foreach ($this->edgeEnhancers() as [$routeEnhancers, $urls, $generations]) {
            $overrides = ['acme-com' => $routeEnhancers, 'archive-acme-com' => $routeEnhancers];
            foreach ($urls as $url) {
                $cases[] = ['match', $url, null, $overrides];
            }
            foreach ($generations as [$pageId, $parameters]) {
                $cases[] = ['generate', $pageId, $parameters, '', 'url', null, $overrides];
            }
        }
        $this->runGroup('enhancers', $cases);
    }

    private function limitToPagesEnhancers(): array
    {
        $simple = [
            'type' => 'Simple',
            'routePath' => '/enhance/{value}',
            '_arguments' => ['value' => 'testing/value'],
            'requirements' => ['value' => '\d+'],
        ];
        $variants = [];
        foreach ([[1100], [1200, 9999], ['page["doktype"] == 1'], ['page["doktype"] == 199'], [42, 'page["title"] == "EN: Features"'], ['invalid_expression!!!'], [''], ['page["uid"] == 1460 && page["doktype"] == 1']] as $limitation) {
            $variants[] = ['Enhancer' => $simple + ['limitToPages' => $limitation]];
        }
        return $variants;
    }

    /**
     * Enhancer configurations beyond the upstream tests: errors, nested and long names.
     */
    private function edgeEnhancers(): array
    {
        $longNamespace = 'tx_very_long_extension_name_with_plugin';
        return [
            [['Enhancer' => ['type' => 'Unknown']], ['https://acme.us/welcome'], [[1100, ['a' => 'b']]]],
            [['Enhancer' => ['type' => '']], ['https://acme.us/welcome'], []],
            [['Enhancer' => ['type' => 'PageType', 'map' => 'invalid']], ['https://acme.us/welcome'], []],
            [['Enhancer' => ['type' => 'Simple', 'routePath' => '/{value}', 'aspects' => ['value' => ['type' => 'Unknown']]]], ['https://acme.us/welcome/x'], []],
            [['Enhancer' => ['type' => 'Simple', 'routePath' => '/r/{value}', 'aspects' => ['value' => ['type' => 'StaticRangeMapper', 'start' => '1', 'end' => '2000']]]], ['https://acme.us/welcome/r/5'], []],
            [['Enhancer' => ['type' => 'Simple', 'routePath' => '/r/{a}/{b}/{c}', 'aspects' => [
                'a' => ['type' => 'StaticRangeMapper', 'start' => '01', 'end' => '30'],
                'b' => ['type' => 'StaticRangeMapper', 'start' => 'a', 'end' => 'z'],
                'c' => ['type' => 'StaticRangeMapper', 'start' => '100', 'end' => '120'],
            ]]], ['https://acme.us/welcome/r/05/c/110', 'https://acme.us/welcome/r/5/c/110'], [[1100, ['a' => '05', 'b' => 'c', 'c' => '110']]]],
            [['Enhancer' => ['type' => 'Simple', 'routePath' => '/r/{a}/{b}', 'aspects' => [
                'a' => ['type' => 'StaticRangeMapper', 'start' => '01', 'end' => '20'],
                'b' => ['type' => 'StaticRangeMapper', 'start' => '20', 'end' => '1'],
            ]]], ['https://acme.us/welcome/r/07/13'], [[1100, ['a' => '07', 'b' => '13']]]],
            [['Enhancer' => ['type' => 'Plugin', 'namespace' => $longNamespace, 'routePath' => '/list/{page/number}/{category}', '_arguments' => ['page/number' => 'pagination/current'], 'defaults' => ['category' => 'all'], 'requirements' => ['page/number' => '\d+']]],
                ['https://acme.us/welcome/list/3', 'https://acme.us/welcome/list/3/news', 'https://acme.us/welcome/list/x/news'],
                [[1100, [$longNamespace => ['pagination' => ['current' => '3'], 'category' => 'news']]], [1100, [$longNamespace => ['pagination' => ['current' => '3']]]], [1100, [$longNamespace => ['pagination' => ['current' => 'x']]]]]],
            [['Enhancer' => ['type' => 'Simple', 'routePath' => '/archive/{year}/{month}', 'defaults' => ['month' => '01'], 'requirements' => ['year' => '\d{4}', 'month' => '\d{2}'], 'static' => ['year' => true, 'month' => true]]],
                ['https://acme.us/welcome/archive/2024', 'https://acme.us/welcome/archive/2024/05', 'https://acme.us/welcome/archive/2024/05/', 'https://acme.us/welcome/archive/24'],
                [[1100, ['year' => '2024']], [1100, ['year' => '2024', 'month' => '05']], [1100, ['year' => '2024', 'month' => '01', 'other' => 'x']], [1100, ['year' => '24']]]],
            [['Enhancer' => ['type' => 'Extbase', 'extension' => 'Blog_Example', 'plugin' => 'Posts', 'defaultController' => 'Post::list', 'routes' => [
                ['routePath' => '/', '_controller' => 'Post::list'],
                ['routePath' => '/page/{page}', '_controller' => 'Post::list', '_arguments' => ['page' => 'currentPage']],
                ['routePath' => '/{post}', '_controller' => 'Post::show'],
                ['routePath' => '/tag/{tag}', '_controller' => 'Tag::show'],
            ], 'defaults' => ['page' => '1'], 'requirements' => ['page' => '\d+', 'post' => '[a-z-]+']]],
                ['https://acme.us/welcome/', 'https://acme.us/welcome/page/2', 'https://acme.us/welcome/my-post', 'https://acme.us/welcome/tag/news', 'https://acme.us/welcome/page/x'],
                [[1100, ['tx_blogexample_posts' => ['action' => 'list']]], [1100, ['tx_blogexample_posts' => ['currentPage' => '2']]], [1100, ['tx_blogexample_posts' => ['controller' => 'Post', 'action' => 'show', 'post' => 'my-post']]], [1100, ['tx_blogexample_posts' => ['controller' => 'Tag', 'action' => 'show', 'tag' => 'news']]], [1100, ['tx_blogexample_posts' => ['controller' => 'Other', 'action' => 'show']]]]],
            [['PageType' => ['type' => 'PageType', 'default' => '/', 'index' => 'home', 'map' => ['/' => 0, 'feed.xml' => 100, '.json' => 26, 'sitemap.xml' => '1533906435']]],
                ['https://acme.us/welcome/', 'https://acme.us/welcome/feed.xml', 'https://acme.us/welcome.json', 'https://acme.us/home.json', 'https://acme.us/feed.xml', 'https://acme.us/welcome/sitemap.xml', 'https://acme.us/welcome.xml', 'https://acme.us/welcome'],
                [[1100, ['type' => '100']], [1100, ['type' => '26']], [1000, ['type' => '26']], [1100, ['type' => '0']], [1100, ['type' => '99']], [1100, ['type' => '1533906435', 'foo' => 'bar']]]],
        ];
    }

    /**
     * Writes the sites, then records site matching, routing and generation for the slugs and
     * pages of the database, plus extra URLs and generations.
     */
    private function group(string $name, array $sites, array $parameterSets, array $extraUrls = [], array $extraGenerations = [], ?array $pageIds = null, bool $slugUrls = true): void
    {
        $this->writeSites($sites);
        $finder = $this->get(SiteFinder::class);
        $urls = [];
        $bases = [];
        foreach ($finder->getAllSites(false) as $site) {
            $bases[] = (string)$site->getBase();
            foreach ($site->getAllLanguages() as $language) {
                $bases[] = (string)$language->getBase();
            }
        }
        $slugs = $this->get(ConnectionPool::class)->getConnectionForTable('pages')
            ->executeQuery('SELECT DISTINCT slug FROM pages ORDER BY slug')->fetchFirstColumn();
        foreach ($slugUrls ? array_unique($bases) : [] as $base) {
            if (!str_contains($base, '//')) {
                $base = 'https://example.com' . $base;
            }
            $trimmed = rtrim($base, '/');
            foreach ($slugs as $slug) {
                $urls[] = $trimmed . $slug;
                if ($slug !== '/') {
                    $urls[] = $trimmed . rtrim($slug, '/') . '/';
                }
            }
            $urls[] = $trimmed . '/unknown-page';
            $urls[] = $base . '?id=1100';
            $urls[] = $base . '?id=1100&L=1';
            $urls[] = $base . '?id=99999&L=0';
            $urls[] = $trimmed . '/welcome?testing[value]=1&other=2';
            $urls[] = $trimmed . '/index.php?id=1100&type=1';
        }
        $cases = [];
        foreach (array_unique(array_merge($urls, $extraUrls)) as $url) {
            $cases[] = ['match', $url];
        }
        $cases[] = ['match', 'https://website.local/en-en/welcome', ['workspace' => 1]];
        $cases[] = ['match', 'https://website.local/en-en/welcome-modified', ['workspace' => 1]];
        $cases[] = ['match', 'https://website.local/en-en/bye', ['workspace' => 1]];
        $cases[] = ['match', 'https://website.local/en-en/never-visible-working-on-it', ['hiddenPages' => true]];
        $pages = $this->get(ConnectionPool::class)->getConnectionForTable('pages')
            ->executeQuery('SELECT uid FROM pages WHERE sys_language_uid = 0 AND t3ver_wsid = 0 ORDER BY uid')->fetchFirstColumn();
        foreach ($pageIds ?? $pages as $pageId) {
            try {
                $site = $finder->getSiteByPageId((int)$pageId);
            } catch (\Throwable) {
                continue;
            }
            foreach (array_keys($site->getAllLanguages()) as $languageId) {
                foreach ($parameterSets as $index => $parameters) {
                    $fragment = $index === 1 ? 'section-' . $languageId : '';
                    $type = $index === 2 ? 'absolute' : 'url';
                    $cases[] = ['generate', (int)$pageId, $parameters + ['_language' => $languageId], $fragment, $type, null, [], true];
                }
            }
        }
        foreach ($extraGenerations as [$pageId, $parameters]) {
            $cases[] = ['generate', $pageId, $parameters, '', 'url', null, [], true];
        }
        $cases[] = ['generate', 1100, ['_language' => 9], '', 'url'];
        $cases[] = ['generate', 99999, [], '', 'url', null, [], false, 'website-local'];
        $cases[] = ['generate', 1100, ['_language' => 0], '', 'url', ['workspace' => 1]];
        $this->runGroup($name, $cases);
    }

    private function writeSites(array $sites): void
    {
        GeneralUtility::rmdir($this->instancePath . '/typo3conf/sites', true);
        foreach ($sites as [$identifier, $site, $languages]) {
            $this->writeSiteConfiguration($identifier, $site, $languages);
        }
        $this->get(CacheManager::class)->flushCaches();
    }

    private function runGroup(string $name, array $cases): void
    {
        $finder = $this->get(SiteFinder::class);
        $sites = [];
        foreach ($finder->getAllSites(false) as $site) {
            $sites[] = [
                'identifier' => $site->getIdentifier(),
                'rootPageId' => $site->getRootPageId(),
                'configuration' => self::encode($site->getRawConfiguration()),
                'conditions' => $this->conditions($site->getRawConfiguration()),
            ];
        }
        $invalid = [];
        foreach ($this->get(SiteConfiguration::class)->getInvalidSites(false) as $identifier => $site) {
            $invalid[] = ['identifier' => $identifier, 'rootPageId' => $site['rootPageId'] ?? null];
        }
        $recorded = [];
        $this->overrides = [];
        $this->overrideValues = [];
        $queue = $cases;
        while ($queue !== []) {
            $case = array_shift($queue);
            if ($case[0] === 'match') {
                $recorded[] = $this->match($case[1], $case[2] ?? null, $case[3] ?? []);
            } else {
                $result = $this->generate($case[1], $case[2], $case[3], $case[4], $case[5] ?? null, $case[6] ?? [], $case[8] ?? null);
                $recorded[] = $result;
                $uri = $result['result']['uri'] ?? '';
                if (($case[7] ?? false) && str_contains($uri, '//')) {
                    $queue[] = ['match', $uri, $case[5] ?? null, $case[6] ?? []];
                }
            }
        }
        $this->groups[] = [
            'name' => $name,
            'hidePagesIfNotTranslatedByDefault' => (bool)($GLOBALS['TYPO3_CONF_VARS']['FE']['hidePagesIfNotTranslatedByDefault'] ?? false),
            'configuration' => [
                'encryptionKey' => $GLOBALS['TYPO3_CONF_VARS']['SYS']['encryptionKey'],
                'cacheHash' => self::encode($GLOBALS['TYPO3_CONF_VARS']['FE']['cacheHash']),
                'pageNotFoundOnCHashError' => (bool)($GLOBALS['TYPO3_CONF_VARS']['FE']['pageNotFoundOnCHashError'] ?? true),
                'allowInsecureSiteResolutionByQueryParameters' => (bool)($GLOBALS['TYPO3_CONF_VARS']['SYS']['features']['security.frontend.allowInsecureSiteResolutionByQueryParameters'] ?? false),
            ],
            'sites' => $sites,
            'invalidSites' => $invalid,
            'overrides' => $this->overrideValues,
            'cases' => $recorded,
        ];
    }

    /**
     * Verdicts of the base variant conditions of a site configuration.
     */
    private function conditions(array $configuration): array|\stdClass
    {
        $conditions = [];
        $variants = $configuration['baseVariants'] ?? [];
        foreach ($configuration['languages'] ?? [] as $language) {
            $variants = array_merge($variants, $language['baseVariants'] ?? []);
        }
        foreach ($variants as $variant) {
            $condition = (string)($variant['condition'] ?? '');
            try {
                $conditions[$condition] = (bool)GeneralUtility::makeInstance(Resolver::class, 'site', [])->evaluate($condition);
            } catch (\Symfony\Component\ExpressionLanguage\SyntaxError) {
                $conditions[$condition] = 'syntax';
            }
        }
        return $conditions === [] ? new \stdClass() : $conditions;
    }

    private function prepare(?array $context): Context
    {
        $context ??= [];
        $GLOBALS['EXEC_TIME'] = $GLOBALS['SIM_EXEC_TIME'] = self::TIME;
        $GLOBALS['ACCESS_TIME'] = $GLOBALS['SIM_ACCESS_TIME'] = self::TIME - self::TIME % 60;
        $cacheManager = $this->get(CacheManager::class);
        $cacheManager->getCache('runtime')->flush();
        $cacheManager->getCache('rootline')->flush();
        $instance = $this->get(Context::class);
        $instance->setAspect('workspace', new WorkspaceAspect($context['workspace'] ?? 0));
        $instance->setAspect('visibility', new VisibilityAspect($context['hiddenPages'] ?? false, false, false, false));
        $instance->setAspect('date', new DateTimeAspect(DateTimeFactory::createFromTimestamp(self::TIME)));
        $instance->setAspect('frontend.user', new UserAspect(null, [0, -1]));
        $instance->setAspect('language', new LanguageAspect());
        return $instance;
    }

    /**
     * The index of route enhancer overrides in the table of the group.
     */
    private function overridesIndex(array $overrides): int
    {
        $key = json_encode($overrides);
        if (!isset($this->overrides[$key])) {
            $this->overrides[$key] = count($this->overrides);
            $this->overrideValues[] = self::encode($overrides);
        }
        return $this->overrides[$key];
    }

    private function siteFor(Site $site, array $overrides): Site
    {
        if (!isset($overrides[$site->getIdentifier()])) {
            return $site;
        }
        $configuration = $site->getRawConfiguration();
        $configuration['routeEnhancers'] = $overrides[$site->getIdentifier()];
        return new Site($site->getIdentifier(), $site->getRootPageId(), $configuration);
    }

    private function match(string $url, ?array $context, array $overrides): array
    {
        $case = ['kind' => 'match', 'url' => $url];
        if ($context !== null) {
            $case['context'] = $context;
        }
        if ($overrides !== []) {
            $case['overrides'] = $this->overridesIndex($overrides);
        }
        $contextObject = $this->prepare($context);
        try {
            $uri = new Uri($url);
        } catch (\Throwable $e) {
            $case['site'] = self::exception($e);
            return $case;
        }
        parse_str($uri->getQuery(), $queryParams);
        $case['queryParams'] = self::encode($queryParams);
        $request = (new ServerRequest($uri, 'GET'))
            ->withQueryParams($queryParams)
            ->withAttribute('normalizedParams', NormalizedParams::createFromServerParams(['SCRIPT_NAME' => '/index.php', 'HTTP_HOST' => $uri->getHost(), 'HTTPS' => 'on']));
        try {
            $routeResult = $this->get(SiteMatcher::class)->matchRequest($request);
        } catch (\Throwable $e) {
            $case['site'] = self::exception($e);
            return $case;
        }
        $site = $routeResult->getSite();
        $case['site'] = [
            'identifier' => $site instanceof Site ? $site->getIdentifier() : null,
            'language' => $routeResult->getLanguage()?->getLanguageId(),
            'tail' => $routeResult->getTail(),
            'uri' => (string)$routeResult->getUri(),
        ];
        if (!$site instanceof Site || $routeResult->getLanguage() === null) {
            return $case;
        }
        try {
            $pageArguments = (new PageRouter($this->siteFor($site, $overrides), $contextObject))->matchRequest($request, $routeResult);
        } catch (\Throwable $e) {
            $case['router'] = self::exception($e);
            return $case;
        }
        $case['router'] = [
            'pageId' => $pageArguments->getPageId(),
            'pageType' => $pageArguments->getPageType(),
            'dirty' => $pageArguments->areDirty(),
            'arguments' => self::encode($pageArguments->getArguments()),
            'routeArguments' => self::encode($pageArguments->getRouteArguments()),
            'staticArguments' => self::encode($pageArguments->getStaticArguments()),
            'dynamicArguments' => self::encode($pageArguments->getDynamicArguments()),
            'queryArguments' => self::encode($pageArguments->getQueryArguments()),
            'cHash' => $this->validate($request, $pageArguments),
        ];
        return $case;
    }

    /**
     * What PageArgumentValidator makes of the arguments.
     */
    private function validate(ServerRequestInterface $request, PageArguments $pageArguments): mixed
    {
        try {
            $validator = new PageArgumentValidator(
                new CacheHashCalculator(new CacheHashConfiguration(), GeneralUtility::makeInstance(HashService::class)),
                new NullLogger()
            );
        } catch (\Throwable $e) {
            return self::exception($e);
        }
        $handler = new class () implements RequestHandlerInterface {
            public ?ServerRequestInterface $request = null;

            public function handle(ServerRequestInterface $request): ResponseInterface
            {
                $this->request = $request;
                return new Response();
            }
        };
        try {
            $response = $validator->process($request->withAttribute('routing', $pageArguments), $handler);
        } catch (\Throwable $e) {
            return self::exception($e);
        }
        return match ($response->getStatusCode()) {
            200 => $handler->request->getAttribute('frontend.cache.instruction')->isCachingAllowed() ? 'valid' : 'cachingDisabled',
            308 => ['redirect' => $response->getHeaderLine('location')],
            404 => ['notFound' => $response->getHeaderLine('X-Oracle-Reason')],
            default => ['status' => $response->getStatusCode()],
        };
    }

    private function generate(int $pageId, array $parameters, string $fragment, string $type, ?array $context, array $overrides, ?string $identifier): array
    {
        $case = ['kind' => 'generate', 'pageId' => $pageId, 'parameters' => self::encode($parameters), 'fragment' => $fragment, 'type' => $type];
        if ($context !== null) {
            $case['context'] = $context;
        }
        if ($overrides !== []) {
            $case['overrides'] = $this->overridesIndex($overrides);
        }
        if ($identifier !== null) {
            $case['siteBy'] = $identifier;
        }
        $contextObject = $this->prepare($context);
        try {
            $site = $identifier !== null
                ? $this->get(SiteFinder::class)->getSiteByIdentifier($identifier)
                : $this->get(SiteFinder::class)->getSiteByPageId($pageId);
        } catch (\Throwable $e) {
            $case['site'] = null;
            $case['result'] = self::exception($e);
            return $case;
        }
        $case['site'] = $site->getIdentifier();
        $this->prepare($context);
        try {
            $uri = (new PageRouter($this->siteFor($site, $overrides), $contextObject))->generateUri($pageId, $parameters, $fragment, $type);
            $case['result'] = ['uri' => (string)$uri];
        } catch (\Throwable $e) {
            $case['result'] = self::exception($e);
        }
        return $case;
    }

    private function normalizedParams(): array
    {
        $normalizedParams = NormalizedParams::createFromServerParams(['SCRIPT_NAME' => '/index.php', 'HTTP_HOST' => 'example.com', 'HTTPS' => 'on']);
        return ['scriptName' => $normalizedParams->getScriptName(), 'sitePath' => $normalizedParams->getSitePath()];
    }

    private static function exception(\Throwable $e): array
    {
        return ['exception' => ['class' => get_class($e), 'code' => $e->getCode(), 'message' => $e->getMessage()]];
    }

    /**
     * PHP values with key order and types: arrays as key/value pairs.
     */
    private static function encode(mixed $value): mixed
    {
        if (is_array($value)) {
            $pairs = [];
            foreach ($value as $key => $item) {
                $pairs[] = [$key, self::encode($item)];
            }
            return ['a' => $pairs];
        }
        if (is_float($value)) {
            return ['float' => var_export($value, true)];
        }
        if (is_object($value)) {
            throw new \RuntimeException('Cannot record ' . get_class($value), 1765400000);
        }
        return $value;
    }

    private function environment(): array
    {
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('pages');
        $schema = $connection
            ->executeQuery("SELECT sql FROM sqlite_master WHERE tbl_name IN ('pages', 'sys_refindex') AND sql IS NOT NULL ORDER BY rowid")
            ->fetchFirstColumn();
        $types = [];
        foreach ($GLOBALS['TCA']['pages']['types'] ?? [] as $doktype => $configuration) {
            $types[$doktype] = array_intersect_key($configuration, ['isViewable' => true]) ?: new \stdClass();
        }
        return [
            'schema' => $schema,
            'tca' => [
                'pages' => [
                    'ctrl' => $GLOBALS['TCA']['pages']['ctrl'],
                    'columns' => array_map(static fn(array $column): array => ['config' => $column['config'] ?? []], $GLOBALS['TCA']['pages']['columns']),
                    'types' => $types,
                ],
            ],
        ];
    }

    private function allRows(string $table): array
    {
        return $this->get(ConnectionPool::class)->getConnectionForTable($table)
            ->executeQuery('SELECT * FROM ' . $table . ' ORDER BY rowid')
            ->fetchAllAssociative();
    }
}
