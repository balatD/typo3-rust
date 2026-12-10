<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Condition;

use PHPUnit\Framework\Attributes\DataProvider;
use PHPUnit\Framework\Attributes\Test;
use TYPO3\CMS\Core\Authentication\BackendUserAuthentication;
use TYPO3\CMS\Core\Context\Context;
use TYPO3\CMS\Core\Context\DateTimeAspect;
use TYPO3\CMS\Core\Context\LanguageAspect;
use TYPO3\CMS\Core\Context\UserAspect;
use TYPO3\CMS\Core\Context\VisibilityAspect;
use TYPO3\CMS\Core\Context\WorkspaceAspect;
use TYPO3\CMS\Core\Core\ApplicationContext;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Domain\DateTimeFactory;
use TYPO3\CMS\Core\ExpressionLanguage\RequestWrapper;
use TYPO3\CMS\Core\ExpressionLanguage\Resolver;
use TYPO3\CMS\Core\Http\NormalizedParams;
use TYPO3\CMS\Core\Information\Typo3Version;
use TYPO3\CMS\Core\Http\ServerRequest;
use TYPO3\CMS\Core\Routing\PageArguments;
use TYPO3\CMS\Core\Session\UserSession;
use TYPO3\CMS\Core\Site\Entity\NullSite;
use TYPO3\CMS\Core\Site\Entity\SiteInterface;
use TYPO3\CMS\Core\Site\Entity\SiteLanguage;
use TYPO3\CMS\Core\Site\SiteFinder;
use TYPO3\CMS\Core\Tests\Functional\SiteHandling\SiteBasedTestTrait;
use TYPO3\CMS\Core\TypoScript\IncludeTree\IncludeNode\ConditionInclude;
use TYPO3\CMS\Core\TypoScript\IncludeTree\Visitor\IncludeTreeConditionMatcherVisitor;
use TYPO3\CMS\Core\TypoScript\Tokenizer\Token\Token;
use TYPO3\CMS\Core\TypoScript\Tokenizer\Token\TokenType;
use TYPO3\CMS\Frontend\Authentication\FrontendUserAuthentication;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

/**
 * Records condition evaluation (ExpressionLanguage\Resolver with the core providers and
 * IncludeTreeConditionMatcherVisitor) for the Rust port.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/condition/oracle/ConditionOracleTest.php
 */
final class ConditionOracleTest extends FunctionalTestCase
{
    use SiteBasedTestTrait;

    protected array $coreExtensionsToLoad = ['form'];

    private static array $scenarios = [];
    private static array $sites = [];
    private static array $packages = [];

    public static function dataSets(): \Generator
    {
        $own = [__DIR__ . '/Fixtures/pages.csv'];
        $query = ['id' => '1', 'foo' => 'bar', 'nested' => ['a' => ['b' => 'c']], 'tx_news_pi1' => ['news' => '12'], 'useAbsoluteUrls' => '1'];
        $server = [
            'REMOTE_ADDR' => '127.0.0.1',
            'HTTP_HOST' => 'main.example',
            'HTTPS' => 'on',
            'SCRIPT_NAME' => '/index.php',
            'SCRIPT_FILENAME' => '/var/www/html/public/index.php',
            'REQUEST_URI' => '/?id=1&foo=bar',
            'QUERY_STRING' => 'id=1&foo=bar',
            'HTTP_USER_AGENT' => 'Oracle/1.0',
            'HTTP_ACCEPT_LANGUAGE' => 'de-DE,de;q=0.9',
            'HTTP_ACCEPT_ENCODING' => 'gzip',
            'HTTP_REFERER' => 'https://referrer.example/',
        ];
        yield 'anonymous' => [$own, [
            'applicationContext' => null,
            'devIPmask' => ' 127.0.0.1, ::1 ',
            'date' => ['factory', 1700000000],
        ], [
            'root page' => [
                'page' => 1, 'site' => 'main', 'language' => 0,
                'request' => [
                    'uri' => 'https://main.example/?id=1&foo=bar', 'method' => 'GET', 'query' => $query, 'body' => null,
                    'headers' => ['Accept-Language' => 'de-DE,de;q=0.9', 'X-Custom' => ['one', 'two']],
                    'cookies' => ['fe_typo_user' => 'abc', 'consent' => 'yes'], 'server' => $server,
                    'routing' => [1, '0', [], [], ['foo' => 'bar', 'foo_id' => '7']],
                ],
                'contexts' => ['site', 'routing', 'default', 'form'],
            ],
            'folder without request' => ['page' => 7, 'site' => 'main', 'language' => 0, 'request' => null],
            'layout inherited' => ['page' => 3, 'site' => 'main', 'language' => 0, 'request' => null],
            'layout none' => ['page' => 6, 'site' => 'main', 'language' => 2, 'request' => null],
        ]];
        yield 'logged in' => [$own, [
            'applicationContext' => 'Development',
            'devIPmask' => '2001:db8::/32',
            'date' => ['offset', 1735689599, '+05:30'],
            'frontendUser' => ['user' => ['uid' => 13, 'username' => 'jane', 'usergroup' => '1,11'], 'groups' => [1 => 'Members', 11 => 'Premium']],
            'backendUser' => ['user' => ['uid' => 5, 'username' => 'admin', 'admin' => 1], 'groups' => [2 => 'Editors', 7 => 'Reviewers']],
            'workspace' => 3,
            'language' => [1, 1, LanguageAspect::OVERLAYS_MIXED, [0, 'pageNotFound']],
            'visibility' => [true, false, false, true],
            'features' => ['TypoScript.strictSyntax' => false],
        ], [
            'deep page in German' => [
                'page' => 4, 'site' => 'main', 'language' => 1,
                'request' => [
                    'uri' => 'https://development.main.example/de/level-1/level-2/level-3', 'method' => 'POST',
                    'query' => ['tx_news_pi1' => ['news' => '0'], 'testAbsRefPrefix' => 'absolute-with-host'],
                    'body' => ['form' => ['field' => 'value'], 'testAbsRefPrefix' => 'auto', 'pageTitleFirst' => '1'],
                    'headers' => ['Accept' => 'text/html', 'Cookie' => 'consent=no'],
                    'cookies' => ['consent' => 'no'],
                    'server' => [
                        'REMOTE_ADDR' => '2001:db8::42', 'HTTP_HOST' => 'typo3.org:8080', 'SCRIPT_NAME' => '/index.php',
                        'SCRIPT_FILENAME' => '/var/www/html/public/index.php', 'REQUEST_URI' => '/de/level-1/level-2/level-3',
                    ],
                    'routing' => [4, '13', ['foo_id' => '42', 'tx_news_pi1' => ['news' => '12']], ['foo_id' => '42'], ['tx_news_pi1' => ['news' => '0'], 'cHash' => 'abc']],
                    'session' => true,
                ],
                'extra' => ['custom' => ['nested' => ['value' => 'deep']]],
                'contexts' => ['site', 'routing', 'default', 'form'],
            ],
            'level 1 in English' => [
                'page' => 2, 'site' => 'main', 'language' => 0,
                'request' => ['uri' => 'http://main.example/level-1', 'server' => ['REMOTE_ADDR' => '10.11.12.13', 'HTTP_HOST' => 'main.example']],
            ],
        ]];
        yield 'staging' => [$own, [
            'applicationContext' => 'Production/Staging',
            'devIPmask' => '',
            'date' => ['at', -86400],
            'frontendUser' => ['user' => null, 'groups' => []],
            'backendUser' => ['user' => ['uid' => 9, 'username' => 'editor', 'admin' => 0], 'groups' => []],
            'language' => [2, null, LanguageAspect::OVERLAYS_OFF, ['off']],
            'features' => ['oracle.enabled' => true, 'oracle.disabled' => false, 'oracle.truthy' => 1],
        ], [
            'Arabic below no layout' => [
                'page' => 6, 'site' => 'main', 'language' => 2,
                'request' => ['uri' => 'https://staging.main.example/ar/no-layout/below', 'server' => ['REMOTE_ADDR' => '192.168.1.1']],
                'contexts' => ['site', 'routing'],
            ],
            'second site' => [
                'page' => 11, 'site' => 'second', 'language' => 0,
                'request' => ['uri' => 'https://second.example/child', 'server' => ['REMOTE_ADDR' => 'not-an-ip']],
                'extra' => ['applicationContext' => 'Overridden', 'tree' => 'overridden'],
            ],
        ]];
        yield 'future' => [$own, [
            'applicationContext' => 'Production',
            'devIPmask' => '*',
            'date' => ['factory', 4102444800],
        ], [
            'null site without request' => ['page' => 7, 'site' => null, 'language' => 0, 'request' => null, 'localRootLine' => false],
            'no page' => ['page' => 0, 'site' => null, 'language' => null, 'request' => null],
            'typo3 overridden' => [
                'page' => 1, 'site' => 'second', 'language' => 0, 'request' => ['uri' => '/'],
                'extra' => ['typo3' => ['branch' => '12.4'], 'frontend' => null, 'date' => 'not a date', 'features' => []],
            ],
        ]];
        $upstream = 'typo3/sysext/core/Tests/Functional/TypoScript/Fixtures/FrontendTypoScriptFactoryPageLayoutCondition/';
        foreach (['backendLayoutAndNextLevelOnRoot', 'backendLayoutAndNextLevelOnRootSubOverride1', 'backendLayoutAndNextLevelOnRootSubOverride2', 'backendLayoutAndNextLevelOnRootSubOverride3', 'backendLayoutNextLevelOnRoot', 'backendLayoutOnRoot'] as $fixture) {
            $views = [];
            foreach ([1, 2, 3, 4] as $page) {
                $views['page ' . $page] = ['page' => $page, 'site' => 'main', 'language' => 0, 'request' => null, 'expressions' => 'tree', 'optional' => true];
            }
            yield 'upstream ' . $fixture => [[ORIGINAL_ROOT . $upstream . $fixture . '.csv'], ['date' => ['factory', 1700000000]], $views];
        }
    }

    #[DataProvider('dataSets')]
    #[Test]
    public function record(array $csvFiles, array $setup, array $views): void
    {
        foreach ($csvFiles as $csvFile) {
            $this->importCSVDataSet($csvFile);
        }
        // Everything the DefaultProvider snapshots is set before a Resolver exists.
        if ($setup['applicationContext'] ?? null) {
            Environment::initialize(
                new ApplicationContext($setup['applicationContext']),
                Environment::isCli(),
                Environment::isComposerMode(),
                Environment::getProjectPath(),
                Environment::getPublicPath(),
                Environment::getVarPath(),
                Environment::getConfigPath(),
                Environment::getCurrentScript(),
                Environment::isWindows() ? 'WINDOWS' : 'UNIX'
            );
        }
        $GLOBALS['TYPO3_CONF_VARS']['SYS']['devIPmask'] = $setup['devIPmask'] ?? '127.0.0.1,::1';
        foreach ($setup['features'] ?? [] as $feature => $value) {
            $GLOBALS['TYPO3_CONF_VARS']['SYS']['features'][$feature] = $value;
        }
        putenv('RUST_ORACLE_CONDITION=fromEnvironment');
        $context = $this->get(Context::class);
        $date = match ($setup['date'][0]) {
            'factory' => DateTimeFactory::createFromTimestamp($setup['date'][1]),
            'at' => new \DateTimeImmutable('@' . $setup['date'][1]),
            'offset' => (new \DateTimeImmutable('@' . $setup['date'][1]))->setTimezone(new \DateTimeZone($setup['date'][2])),
        };
        $context->setAspect('date', new DateTimeAspect($date));
        $frontendUser = null;
        if (isset($setup['frontendUser'])) {
            $frontendUser = new FrontendUserAuthentication();
            $frontendUser->user = $setup['frontendUser']['user'];
            foreach ($setup['frontendUser']['groups'] as $uid => $title) {
                $frontendUser->userGroups[$uid] = ['uid' => $uid, 'title' => $title];
            }
            $context->setAspect('frontend.user', new UserAspect($frontendUser));
        }
        if (isset($setup['backendUser'])) {
            $backendUser = new BackendUserAuthentication();
            $backendUser->user = $setup['backendUser']['user'];
            foreach ($setup['backendUser']['groups'] as $uid => $title) {
                $backendUser->userGroups[$uid] = ['uid' => $uid, 'title' => $title];
                $backendUser->userGroupsUID[] = $uid;
            }
            $context->setAspect('backend.user', new UserAspect($backendUser));
        }
        if (isset($setup['workspace'])) {
            $context->setAspect('workspace', new WorkspaceAspect($setup['workspace']));
        }
        if (isset($setup['language'])) {
            $context->setAspect('language', new LanguageAspect(...$setup['language']));
        }
        if (isset($setup['visibility'])) {
            $context->setAspect('visibility', new VisibilityAspect(...$setup['visibility']));
        }

        $this->writeSites();
        $finder = $this->get(SiteFinder::class);
        self::$sites = [];
        foreach ($finder->getAllSites() as $site) {
            self::$sites[$site->getIdentifier()] = [
                'rootPageId' => $site->getRootPageId(),
                'configuration' => self::encode($site->getRawConfiguration()),
            ];
        }
        $environment = [
            'applicationContext' => (string)Environment::getContext(),
            'version' => (new Typo3Version())->getVersion(),
            'branch' => (new Typo3Version())->getBranch(),
            'devIPmask' => $GLOBALS['TYPO3_CONF_VARS']['SYS']['devIPmask'],
            'features' => self::encode($GLOBALS['TYPO3_CONF_VARS']['SYS']['features'] ?? []),
            'env' => self::encode(getenv()),
            'context' => $this->context($context),
        ];
        self::$packages = array_keys($this->get(\TYPO3\CMS\Core\Package\PackageManager::class)->getActivePackages());

        $expressions = require __DIR__ . '/expressions.php';
        $expressions = array_values(array_unique(array_merge($expressions, $this->repositoryConditions())));
        $treeExpressions = array_values(array_filter($expressions, static fn(string $e): bool => str_contains($e, 'tree') || str_contains($e, 'page')));

        foreach ($views as $viewName => $view) {
            $page = $view['page'] > 0 ? $this->page($view['page']) : null;
            if ($page === false) {
                continue;
            }
            $site = match ($view['site']) {
                null => new NullSite(),
                default => $finder->getSiteByIdentifier($view['site']),
            };
            $language = $view['language'] === null ? null : $site->getLanguageById($view['language']);
            $rootLine = $this->rootLine($view['page']);
            $topDown = array_reverse($rootLine);

            $recorded = [
                'environment' => $environment,
                'pages' => array_map(self::encode(...), array_column($rootLine, null, 'uid')),
                'variables' => [
                    'pageId' => $view['page'],
                    'page' => $page === null ? null : $page['uid'],
                    'fullRootLine' => $view['page'] > 0 ? array_map(static fn(array $row): int => $row['uid'], $topDown) : null,
                    'localRootLine' => ($view['localRootLine'] ?? true) && $view['page'] > 0 ? array_map(static fn(array $row): int => $row['uid'], $topDown) : null,
                    'site' => $view['site'] ?? ($view['language'] === null ? null : '#NULL'),
                    'siteLanguage' => $view['language'],
                    'extra' => self::encode($view['extra'] ?? []),
                ],
                'request' => null,
                'resolvers' => [],
            ];
            $variables = [];
            if ($view['request'] !== null) {
                [$request, $recorded['request']] = $this->request($view['request'], $site, $language, $frontendUser, $view['site'] ?? '#NULL');
                $variables['request'] = $request;
            }
            if ($view['page'] > 0) {
                $variables['pageId'] = $view['page'];
                $variables['page'] = $page;
                $variables['fullRootLine'] = $topDown;
                if ($view['localRootLine'] ?? true) {
                    $variables['localRootLine'] = $topDown;
                }
            }
            if ($view['language'] !== null) {
                $variables['site'] = $site;
                $variables['siteLanguage'] = $language;
            }
            $variables = array_replace($variables, $view['extra'] ?? []);
            $cases = ($view['expressions'] ?? 'all') === 'tree' ? $treeExpressions : $expressions;

            $matcher = $this->get(IncludeTreeConditionMatcherVisitor::class);
            $matcher->initializeExpressionMatcherWithVariables($variables);
            $resolver = (fn(): Resolver => $this->resolver)->call($matcher);
            $results = [];
            foreach ($cases as $expression) {
                $include = new ConditionInclude();
                $include->setConditionToken(new Token(TokenType::T_VALUE, $expression));
                $verdict = self::capture(static function () use ($matcher, $include): bool {
                    $matcher->visitBeforeChildren($include, 0);
                    return $include->getConditionVerdict();
                });
                $results[] = [$expression, self::capture(static fn(): mixed => $resolver->evaluate($expression)), $verdict];
            }
            $recorded['resolvers'][] = ['context' => 'typoscript', 'matcher' => true, 'cases' => $results];

            foreach ($view['contexts'] ?? [] as $resolverContext) {
                [$resolverVariables, $contextVariables] = match ($resolverContext) {
                    'site' => [[], []],
                    'routing' => [['page' => $page, 'site' => $site, 'siteLanguage' => $language], []],
                    'default' => [['var1' => '1', 'var2' => '2', 'varTrue' => true, 'varFalse' => false, 'varArray' => ['foo' => 'bar']], ['contextVar' => 42, 'contextVar3' => 1, 'var2' => 41]],
                    'form' => [[
                        'formValues' => ['name' => 'Jane', 'age' => 42, 'checkbox' => ['a', 'b']],
                        'stepIdentifier' => 'page-1',
                        'stepType' => 'Page',
                        'finisherIdentifier' => '',
                        'contentObject' => ['uid' => 99, 'CType' => 'form_formframework'],
                        'request' => new RequestWrapper($variables['request'] ?? null),
                        'site' => $site,
                        'siteLanguage' => $language,
                    ], []],
                };
                $resolver = new Resolver($resolverContext, $resolverVariables);
                $results = [];
                foreach ($expressions as $expression) {
                    $results[] = [$expression, self::capture(static fn(): mixed => $resolver->evaluate($expression, $contextVariables))];
                }
                $recorded['resolvers'][] = [
                    'context' => $resolverContext,
                    'variables' => self::encode(array_diff_key($resolverVariables, ['request' => true, 'site' => true, 'siteLanguage' => true, 'page' => true])),
                    'contextVariables' => self::encode($contextVariables),
                    'cases' => $results,
                ];
            }
            self::$scenarios[$this->dataName() . ' / ' . $viewName] = $recorded;
        }
        self::assertTrue(true);
    }

    public static function tearDownAfterClass(): void
    {
        parent::tearDownAfterClass();
        $flags = JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR;
        $scenarios = [];
        foreach (self::$scenarios as $name => $scenario) {
            $resolvers = [];
            foreach ($scenario['resolvers'] as $resolver) {
                $cases = array_map(static fn(array $case): string => json_encode($case, $flags), $resolver['cases']);
                unset($resolver['cases']);
                $resolvers[] = substr(json_encode($resolver, $flags), 0, -1) . ",\"cases\":[\n" . implode(",\n", $cases) . "\n]}";
            }
            unset($scenario['resolvers']);
            $scenarios[] = json_encode($name, $flags) . ':' . substr(json_encode($scenario, $flags), 0, -1)
                . ",\"resolvers\":[\n" . implode(",\n", $resolvers) . "\n]}";
        }
        $json = "{\n\"packages\":" . json_encode(self::$packages, $flags)
            . ",\n\"sites\":" . json_encode(self::$sites, $flags)
            . ",\n\"scenarios\":{\n" . implode(",\n", $scenarios) . "\n}}\n";
        file_put_contents(__DIR__ . '/../tests/fixtures/condition-oracle.json', self::normalizePaths($json));
    }

    private function writeSites(): void
    {
        $this->writeSiteConfiguration('main', [
            'rootPageId' => 1,
            'base' => 'https://main.example/',
            'websiteTitle' => 'Main Website',
            'customAttribute' => 'custom value',
            'baseVariants' => [
                ['base' => 'https://development.main.example/', 'condition' => 'applicationContext == "Development"'],
                ['base' => 'https://broken.main.example/', 'condition' => 'this is not an expression'],
                ['base' => 'https://staging.main.example/', 'condition' => 'like(applicationContext, "Production/Stag*")'],
            ],
            'languages' => [
                ['languageId' => 0, 'title' => 'English', 'navigationTitle' => 'EN', 'locale' => 'en_US.UTF-8', 'base' => '/', 'flag' => 'us', 'websiteTitle' => 'Main EN'],
                ['languageId' => 1, 'title' => 'German', 'locale' => 'de_DE.UTF-8', 'base' => '/de/', 'flag' => 'de', 'fallbackType' => 'fallback', 'fallbacks' => '0', 'hreflang' => 'de-DE'],
                ['languageId' => 2, 'title' => 'Arabic', 'locale' => 'ar_SA.UTF-8', 'base' => '/ar/', 'typo3Language' => 'ar', 'fallbacks' => ''],
                ['languageId' => 3, 'title' => 'French', 'locale' => 'fr_FR.UTF-8', 'base' => '/fr/', 'enabled' => false],
                ['languageId' => 4, 'title' => 'Serbian', 'locale' => 'sr_Latn_RS.UTF-8', 'base' => 'https://sr.main.example:8443/sr/?q=1#top', 'flag' => 'global'],
            ],
            'settings' => ['oracle' => ['answer' => 42, 'name' => 'main', 'list' => ['a', 'b']], 'flag' => true],
            'errorHandling' => [['errorCode' => 404, 'errorHandler' => 'Page', 'errorContentSource' => 't3://page?uid=1']],
        ]);
        $this->writeSiteConfiguration('second', [
            'rootPageId' => 10,
            'base' => '/second/',
            'baseVariants' => [
                ['base' => 'https://future.second.example/', 'condition' => 'date("Y") >= 2100'],
                ['base' => 'https://second.example/', 'condition' => 'date("Y") >= 2000 && compatVersion("12.4")'],
            ],
            'languages' => [
                ['languageId' => 0, 'title' => 'Swiss German', 'locale' => 'de_CH.UTF-8', 'base' => '/'],
            ],
        ]);
    }

    private function context(Context $context): array
    {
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
        ];
    }

    /**
     * @return array{0: ServerRequest, 1: array}
     */
    private function request(array $configuration, SiteInterface $site, ?SiteLanguage $language, ?FrontendUserAuthentication $frontendUser, string $siteName): array
    {
        $request = new ServerRequest(
            $configuration['uri'],
            $configuration['method'] ?? 'GET',
            'php://input',
            $configuration['headers'] ?? [],
            $configuration['server'] ?? []
        );
        $request = $request->withQueryParams($configuration['query'] ?? [])
            ->withCookieParams($configuration['cookies'] ?? [])
            ->withParsedBody($configuration['body'] ?? null)
            ->withAttribute('site', $site)
            ->withAttribute('normalizedParams', NormalizedParams::createFromRequest($request));
        if ($language !== null) {
            $request = $request->withAttribute('language', $language);
        }
        if (isset($configuration['routing'])) {
            $request = $request->withAttribute('routing', new PageArguments(...$configuration['routing']));
        }
        $session = null;
        if ($frontendUser !== null) {
            if ($configuration['session'] ?? false) {
                $session = [
                    'basket' => ['items' => ['a' => 1, 'b' => 2], 'total' => 42],
                    'scalar' => 'text',
                    'object' => (object)['prop' => 'value'],
                ];
                $userSession = UserSession::createNonFixated('oracle-session');
                foreach ($session as $key => $value) {
                    $userSession->set($key, $value);
                }
                (function () use ($userSession): void {
                    $this->userSession = $userSession;
                })->call($frontendUser);
            }
            $request = $request->withAttribute('frontend.user', $frontendUser);
            $session = (fn(): ?UserSession => $this->userSession)->call($frontendUser)?->getData();
        }
        $normalizedParams = $request->getAttribute('normalizedParams');
        $getters = [];
        foreach (get_class_methods($normalizedParams) as $method) {
            if (preg_match('/^(get|is)[A-Z]/', $method)) {
                $getters[$method] = $normalizedParams->$method();
            }
        }
        $routing = $configuration['routing'] ?? null;
        return [$request, [
            'query' => self::encode($request->getQueryParams()),
            'body' => self::encode($request->getParsedBody()),
            'headers' => self::encode($request->getHeaders()),
            'cookies' => self::encode($request->getCookieParams()),
            'site' => $siteName,
            'language' => $language?->getLanguageId(),
            'normalizedParams' => $getters,
            'routing' => $routing === null ? null : [$routing[0], $routing[1], self::encode($routing[2]), self::encode($routing[3]), self::encode($routing[4])],
            'frontendUser' => $frontendUser === null ? null : [
                'user' => self::encode($frontendUser->user),
                'session' => $session === null ? null : self::encode($session),
            ],
        ]];
    }

    private function page(int $uid): array|false
    {
        $fields = ['uid', 'pid', 'sorting', 'hidden', 'doktype', 'title', 'nav_title', 'slug', 'is_siteroot', 'backend_layout', 'backend_layout_next_level', 'sys_language_uid'];
        return $this->get(ConnectionPool::class)->getConnectionForTable('pages')
            ->select($fields, 'pages', ['uid' => $uid])->fetchAssociative();
    }

    /**
     * Bottom-up: the requested page first.
     */
    private function rootLine(int $uid): array
    {
        $rootLine = [];
        while ($uid > 0 && ($row = $this->page($uid)) !== false) {
            $rootLine[] = $row;
            $uid = (int)$row['pid'];
        }
        return $rootLine;
    }

    /**
     * Conditions of the repository's TypoScript, TSconfig and documentation files.
     */
    private function repositoryConditions(): array
    {
        $conditions = [];
        $iterator = new \RecursiveIteratorIterator(new \RecursiveDirectoryIterator(ORIGINAL_ROOT . 'typo3/sysext', \FilesystemIterator::SKIP_DOTS));
        foreach ($iterator as $file) {
            if (!in_array($file->getExtension(), ['typoscript', 'tsconfig', 'rst', 'txt'], true)) {
                continue;
            }
            foreach (file($file->getPathname()) as $line) {
                if (preg_match('/^\s*\[(.+)\]\s*$/', $line, $matches) && !preg_match('/^(end|global|else)$/i', trim($matches[1]))) {
                    $conditions[] = $matches[1];
                }
            }
        }
        $conditions = array_merge($conditions, [
            '6 in tree.rootLineIds', 'backend.user.isLoggedIn', 'foo == "foo"', '1 === ===', '1 == {$aSiteSetting}',
        ]);
        $conditions = array_values(array_unique($conditions));
        sort($conditions);
        return $conditions;
    }

    private static function capture(callable $callable): array
    {
        set_error_handler(static fn(): bool => true);
        try {
            return ['result', self::encode($callable())];
        } catch (\Throwable $e) {
            $message = preg_replace('/,? called in \S+ on line \d+/', '', $e->getMessage());
            $message = preg_replace('/ in \/\S+ on line \d+/', '', $message);
            return ['error', get_class($e), $e->getCode(), self::encodeString($message)[1]];
        } finally {
            restore_error_handler();
        }
    }

    private static function encodeString(string $value): array
    {
        return mb_check_encoding($value, 'UTF-8') ? ['string', $value] : ['bytes', bin2hex($value)];
    }

    private static function encode(mixed $value): array
    {
        return match (true) {
            $value === null => ['null'],
            is_bool($value) => ['bool', $value],
            is_int($value) => ['int', $value],
            is_float($value) => ['float', var_export($value, true)],
            is_string($value) => self::encodeString($value),
            is_array($value) => ['array', array_map(
                static fn($key): array => [is_int($key) ? $key : self::encodeString($key)[1], self::encode($value[$key])],
                array_keys($value)
            )],
            $value instanceof \stdClass => ['object', 'stdClass', null, self::encode(get_object_vars($value))],
            is_object($value) => ['object', get_class($value), $value instanceof \Stringable ? (string)$value : null],
        };
    }

    private static function normalizePaths(string $json): string
    {
        $root = rtrim(ORIGINAL_ROOT, '/');
        return str_replace([Environment::getProjectPath(), $root], ['/instance', '/repository'], $json);
    }
}
