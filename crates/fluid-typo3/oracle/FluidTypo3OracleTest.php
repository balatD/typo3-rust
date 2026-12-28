<?php

declare(strict_types=1);

namespace TYPO3Tests\RustOracleFluid;

use TYPO3\CMS\Backend\Routing\UriBuilder;

/**
 * Records every backend URI the ViewHelpers build, so that the Rust test can answer the
 * same calls with the same URIs.
 */
class RecordingUriBuilder extends UriBuilder
{
    public static array $calls = [];

    public function buildUriFromRoute($name, $parameters = [], $referenceType = self::ABSOLUTE_PATH)
    {
        $call = ['route' => (string)$name, 'parameters' => $parameters, 'referenceType' => (string)$referenceType];
        try {
            $uri = parent::buildUriFromRoute($name, $parameters, $referenceType);
            self::$calls[] = $call + ['uri' => (string)$uri];
            return $uri;
        } catch (\Throwable $e) {
            self::$calls[] = $call + ['error' => ['class' => get_class($e), 'code' => $e->getCode()]];
            throw $e;
        }
    }
}

namespace TYPO3\CMS\RustOracle\FluidTypo3;

use PHPUnit\Framework\Attributes\Test;
use Psr\Http\Message\ServerRequestInterface;
use TYPO3\CMS\Backend\Module\ModuleProvider;
use TYPO3\CMS\Backend\Routing\Router;
use TYPO3\CMS\Core\Authentication\BackendUserAuthentication;
use TYPO3\CMS\Core\Cache\CacheManager;
use TYPO3\CMS\Core\Context\Context;
use TYPO3\CMS\Core\Context\DateTimeAspect;
use TYPO3\CMS\Core\Context\UserAspect;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Core\RequestId;
use TYPO3\CMS\Core\Core\SystemEnvironmentBuilder;
use TYPO3\CMS\Core\Http\NormalizedParams;
use TYPO3\CMS\Core\Http\ServerRequest;
use TYPO3\CMS\Core\Imaging\IconFactory;
use TYPO3\CMS\Core\Imaging\IconRegistry;
use TYPO3\CMS\Core\Imaging\IconSize;
use TYPO3\CMS\Core\Imaging\IconState;
use TYPO3\CMS\Core\Localization\LanguageServiceFactory;
use TYPO3\CMS\Core\Messaging\FlashMessage;
use TYPO3\CMS\Core\Messaging\FlashMessageService;
use TYPO3\CMS\Core\MetaTag\MetaTagManagerRegistry;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\Core\Page\AssetCollector;
use TYPO3\CMS\Core\Page\PageRenderer;
use TYPO3\CMS\Core\PageTitle\RecordTitleProvider;
use TYPO3\CMS\Core\Routing\PageArguments;
use TYPO3\CMS\Core\Site\SiteFinder;
use TYPO3\CMS\Core\Type\ContextualFeedbackSeverity;
use TYPO3\CMS\Core\TypoScript\AST\Node\RootNode;
use TYPO3\CMS\Core\TypoScript\FrontendTypoScript;
use TYPO3\CMS\Fluid\Core\Rendering\RenderingContextFactory;
use TYPO3\CMS\Frontend\Authentication\FrontendUserAuthentication;
use TYPO3\CMS\Frontend\Page\PageInformation;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;
use TYPO3Fluid\Fluid\View\TemplateView;
use TYPO3Tests\RustOracleFluid\RecordingUriBuilder;

/**
 * Renders template snippets through TYPO3's Fluid stack in frontend and backend request
 * contexts and records outputs, exceptions and side effects for the Rust port, plus the
 * markup of every registered icon.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/fluid-typo3/oracle/FluidTypo3OracleTest.php
 */
final class FluidTypo3OracleTest extends FunctionalTestCase
{
    private const EXEC_TIME = 1733400000;
    private const SITE = <<<'YAML'
rootPageId: 1
base: 'https://example.com/'
languages:
  -
    title: English
    enabled: true
    languageId: 0
    base: /
    locale: en_US.UTF-8
    navigationTitle: English
    flag: us
  -
    title: Deutsch
    enabled: true
    languageId: 1
    base: /de/
    locale: de_DE.UTF-8
    navigationTitle: Deutsch
    fallbackType: strict
    flag: de
  -
    title: Français
    enabled: true
    languageId: 2
    base: /fr/
    locale: fr_FR.UTF-8
    navigationTitle: Français
    fallbackType: fallback
    fallbacks: '0'
    flag: fr
YAML;

    protected array $coreExtensionsToLoad = ['fluid', 'extbase', 'frontend', 'backend'];
    protected array $testExtensionsToLoad = [__DIR__ . '/Extensions/rust_oracle_fluid'];
    protected array $configurationToUseInTestInstance = [
        'SYS' => [
            'encryptionKey' => 'rust-oracle-fluid-encryption-key-0123456789abcdef0123456789abcdef',
            'sitename' => 'Oracle <Site> & Co',
            'ddmmyy' => 'd.m.Y',
            'features' => [
                'rustOracleEnabled' => true,
                'rustOracleDisabled' => false,
            ],
        ],
    ];

    private array $contexts = [];
    private array $backendUsers = [];

    protected function setUp(): void
    {
        parent::setUp();
        $this->importCSVDataSet(__DIR__ . '/Fixtures/database.csv');
        $path = Environment::getConfigPath() . '/sites/main';
        @mkdir($path, 0777, true);
        file_put_contents($path . '/config.yaml', self::SITE);
    }

    #[Test]
    public function record(): void
    {
        $this->prepareGlobals();
        $cases = [];
        foreach ($this->caseDefinitions() as $definition) {
            foreach ($definition['contexts'] as $contextName) {
                $case = [
                    'group' => $definition['group'],
                    'context' => $contextName,
                    'template' => $definition['template'],
                ];
                if (isset($definition['timezone'])) {
                    $case['timezone'] = $definition['timezone'];
                }
                if ($definition['paths'] ?? false) {
                    $case['paths'] = true;
                }
                if (isset($definition['flashMessages'])) {
                    $case['flashMessages'] = $definition['flashMessages'];
                }
                $unsupported = $definition['unsupported'] ?? false;
                if ($unsupported === true || (is_array($unsupported) && in_array($contextName, $unsupported, true))) {
                    $case['unsupported'] = true;
                }
                date_default_timezone_set($case['timezone'] ?? 'UTC');
                $cases[] = $case + $this->render($case);
                date_default_timezone_set('UTC');
            }
        }
        $this->write('view-helpers.json', [
            'environment' => $this->environment(),
            'contexts' => $this->contexts,
            'variables' => array_map(self::encode(...), $this->variables()),
            'cases' => $cases,
        ], ['cases']);
        self::assertNotEmpty($cases);
    }

    #[Test]
    public function recordIcons(): void
    {
        $this->prepareGlobals();
        $this->activate('be-admin');
        $registry = $this->get(IconRegistry::class);
        $iconFactory = $this->get(IconFactory::class);
        $runtimeCache = $this->get(CacheManager::class)->getCache('runtime');
        $identifiers = $registry->getAllRegisteredIconIdentifiers();
        $icons = [];
        foreach ($identifiers as $identifier) {
            $entry = ['identifier' => (string)$identifier];
            $configuration = $registry->getIconConfigurationByIdentifier($identifier);
            $entry['provider'] = $configuration['provider'];
            $entry['options'] = $configuration['options'];
            $markup = [];
            $renders = [];
            foreach (IconSize::cases() as $size) {
                foreach ([null, IconState::STATE_DISABLED] as $state) {
                    foreach ([null, 'overlay-hidden', 'rust-oracle-bitmap'] as $overlay) {
                        $runtimeCache->flush();
                        $key = $size->value . '|' . ($state?->value ?? '') . '|' . ($overlay ?? '');
                        try {
                            $html = $iconFactory->getIcon((string)$identifier, $size, $overlay, $state)->render();
                        } catch (\Throwable $e) {
                            $html = 'EXCEPTION ' . get_class($e) . ' ' . $e->getCode();
                        }
                        if ($key === 'small||') {
                            $markup['small'] = $html;
                        }
                        $renders[] = $key . "\n" . $html;
                    }
                }
            }
            $runtimeCache->flush();
            try {
                $markup['inline'] = $iconFactory->getIcon((string)$identifier, IconSize::SMALL)->render('inline');
            } catch (\Throwable $e) {
                $markup['inline'] = 'EXCEPTION ' . get_class($e) . ' ' . $e->getCode();
            }
            $entry['markup'] = $markup;
            $entry['hash'] = md5(implode("\n---\n", $renders));
            $icons[] = $entry;
        }
        $records = [];
        foreach ($this->recordIconCases() as [$table, $row, $size]) {
            $runtimeCache->flush();
            try {
                $result = ['output' => $iconFactory->getIconForRecord($table, $row, IconSize::from($size))->render()];
            } catch (\Throwable $e) {
                $result = ['error' => ['class' => get_class($e), 'code' => $e->getCode(), 'message' => $e->getMessage()]];
            }
            $records[] = ['table' => $table, 'row' => self::encode($row), 'size' => $size] + $result;
        }
        $extensions = [];
        foreach (['txt', 'pdf', 'jpg', 'unknown', 'folder', 'mount', 'youtube', ''] as $extension) {
            $runtimeCache->flush();
            $extensions[] = ['extension' => $extension, 'output' => $iconFactory->getIconForFileExtension($extension, IconSize::MEDIUM)->render()];
        }
        $this->write('icons.json', [
            'environment' => $this->environment(),
            'contexts' => ['be-admin' => $this->contexts['be-admin']],
            'icons' => $icons,
            'records' => $records,
            'extensions' => $extensions,
        ], ['icons', 'records']);
        self::assertNotEmpty($icons);
    }

    private function prepareGlobals(): void
    {
        foreach ([1, 2] as $uid) {
            $this->backendUsers[$uid] = $this->setUpBackendUser($uid);
        }
        date_default_timezone_set('UTC');
        $GLOBALS['EXEC_TIME'] = self::EXEC_TIME;
        $GLOBALS['SIM_EXEC_TIME'] = self::EXEC_TIME;
        $GLOBALS['SIM_ACCESS_TIME'] = self::EXEC_TIME;
        $this->get(Context::class)->setAspect('date', new DateTimeAspect(new \DateTimeImmutable('@' . self::EXEC_TIME)));
        $this->get(Context::class)->setAspect('backend.user', new UserAspect());
        unset($GLOBALS['BE_USER'], $GLOBALS['LANG'], $GLOBALS['TYPO3_REQUEST']);
        // Created without backend user, like in the frontend.
        $this->get(PageRenderer::class);
    }

    /**
     * Sets the globals and aspects of a context and returns its request.
     */
    private function activate(string $name): ?ServerRequestInterface
    {
        $context = $this->get(Context::class);
        unset($GLOBALS['BE_USER'], $GLOBALS['LANG'], $GLOBALS['TYPO3_REQUEST']);
        $context->setAspect('frontend.user', new UserAspect(null, [0, -1]));
        $context->setAspect('backend.user', new UserAspect());
        if ($name === 'none') {
            $this->contexts[$name] ??= null;
            return null;
        }
        $site = $this->get(SiteFinder::class)->getSiteByIdentifier('main');
        $frontend = str_starts_with($name, 'fe');
        [$url, $languageId, $userId] = match ($name) {
            'fe' => ['https://example.com/about', 0, 0],
            'fe-de' => ['https://example.com/de/ueber-uns', 1, 0],
            'fe-fr' => ['https://example.com/fr/a-propos', 2, 0],
            'fe-user' => ['https://example.com/about?tx_news%5Bid%5D=3', 0, 0],
            'be-admin' => ['https://example.com/typo3/module/web/layout?id=2', 0, 1],
            'be-editor' => ['https://example.com/typo3/module/web/layout?id=2&lang=1', 0, 2],
        };
        $parts = parse_url($url);
        $serverParams = [
            'HTTP_HOST' => 'example.com',
            'SERVER_NAME' => 'example.com',
            'SERVER_PORT' => '443',
            'HTTPS' => 'on',
            'REMOTE_ADDR' => '127.0.0.1',
            'REQUEST_METHOD' => 'GET',
            'SCRIPT_NAME' => $frontend ? '/index.php' : '/typo3/index.php',
            'PHP_SELF' => $frontend ? '/index.php' : '/typo3/index.php',
            'SCRIPT_FILENAME' => Environment::getPublicPath() . ($frontend ? '/index.php' : '/typo3/index.php'),
            'DOCUMENT_ROOT' => Environment::getPublicPath(),
            'QUERY_STRING' => $parts['query'] ?? '',
            'REQUEST_URI' => $parts['path'] . (isset($parts['query']) ? '?' . $parts['query'] : ''),
        ];
        parse_str($parts['query'] ?? '', $queryParams);
        $request = (new ServerRequest($url, 'GET', null, [], $serverParams))->withQueryParams($queryParams);
        $request = $request->withAttribute('normalizedParams', NormalizedParams::createFromRequest($request));
        $record = [
            'type' => $frontend ? 'fe' : 'be',
            'uri' => $url,
            'queryParams' => self::encode($queryParams),
            'requestUri' => $request->getAttribute('normalizedParams')->getRequestUri(),
            'siteUrl' => $request->getAttribute('normalizedParams')->getSiteUrl(),
            'sitePath' => $request->getAttribute('normalizedParams')->getSitePath(),
        ];
        if ($frontend) {
            $typoScript = new FrontendTypoScript(new RootNode(), [], [], []);
            $setup = [
                'lib.' => [
                    'text' => 'TEXT',
                    'text.' => ['value' => 'From TypoScript'],
                ],
                'plugin.' => [
                    'tx_rustoraclefluid.' => [
                        '_LOCAL_LANG.' => [
                            'default.' => ['overridden' => 'Overridden by TypoScript'],
                            'de.' => ['overridden' => 'Von TypoScript überschrieben'],
                        ],
                    ],
                ],
            ];
            $typoScript->setSetupArray($setup);
            $typoScript->setConfigArray([]);
            $pageInformation = new PageInformation();
            $pageInformation->setId(2);
            $request = $request
                ->withAttribute('applicationType', SystemEnvironmentBuilder::REQUESTTYPE_FE)
                ->withAttribute('site', $site)
                ->withAttribute('language', $site->getLanguageById($languageId))
                ->withAttribute('routing', new PageArguments(2, '0', []))
                ->withAttribute('frontend.typoscript', $typoScript)
                ->withAttribute('frontend.page.information', $pageInformation);
            $record += ['language' => $languageId, 'pageId' => 2, 'setup' => $setup];
            if ($name === 'fe-user') {
                $user = new FrontendUserAuthentication();
                $user->user = ['uid' => 7, 'username' => 'member'];
                $user->userGroups = [3 => ['uid' => 3, 'title' => 'Members'], 5 => ['uid' => 5, 'title' => 'VIP']];
                $aspect = new UserAspect($user);
                $context->setAspect('frontend.user', $aspect);
                $record['frontendUser'] = ['id' => 7, 'groupIds' => $aspect->getGroupIds(), 'groupNames' => $aspect->getGroupNames()];
            } else {
                $record['frontendUser'] = ['id' => 0, 'groupIds' => [0, -1], 'groupNames' => []];
            }
        } else {
            $backendUser = $this->backendUsers[$userId];
            $GLOBALS['BE_USER'] = $backendUser;
            $context->setAspect('backend.user', new UserAspect($backendUser));
            $GLOBALS['LANG'] = $this->get(LanguageServiceFactory::class)->createFromUserPreferences($backendUser);
            $route = $this->get(Router::class)->getRoute('web_layout');
            $module = $this->get(ModuleProvider::class)->getModule('web_layout', null, false);
            $request = $request
                ->withAttribute('applicationType', SystemEnvironmentBuilder::REQUESTTYPE_BE)
                ->withAttribute('route', $route)
                ->withAttribute('module', $module);
            $groups = [];
            foreach ($backendUser->userGroups as $group) {
                $groups[] = ['uid' => (int)$group['uid'], 'title' => (string)$group['title']];
            }
            $record += [
                'route' => $route->getOption('_identifier'),
                'module' => $module?->getIdentifier(),
                'backendUser' => self::encode($backendUser->user),
                'backendUserGroups' => $groups,
                'frontendUser' => ['id' => 0, 'groupIds' => [0, -1], 'groupNames' => []],
            ];
        }
        $GLOBALS['TYPO3_REQUEST'] = $request;
        $this->contexts[$name] ??= $record;
        return $request;
    }

    private function render(array $case): array
    {
        // Flushed before the request is built: sites found later are the request's instances.
        $this->get(CacheManager::class)->getCache('runtime')->flush();
        $request = $this->activate($case['context']);
        // Every rendering parses its template, like the port, which has no template compiler.
        $this->get(CacheManager::class)->getCache('fluid_template')->flush();
        $assetCollector = $this->get(AssetCollector::class);
        $pageRenderer = $this->get(PageRenderer::class);
        $metaTags = $this->get(MetaTagManagerRegistry::class);
        $assetState = $assetCollector->getState();
        $pageRendererState = $pageRenderer->getState();
        $metaTagState = $metaTags->getState();
        $flashMessageService = $this->get(FlashMessageService::class);
        foreach ($case['flashMessages'] ?? [] as [$queue, $message, $title, $severity]) {
            $flashMessageService->getMessageQueueByIdentifier($queue)->enqueue(
                new FlashMessage($message, $title, ContextualFeedbackSeverity::from($severity))
            );
        }
        RecordingUriBuilder::$calls = [];
        $paths = ($case['paths'] ?? false) ? [
            'partialRootPaths' => ['EXT:rust_oracle_fluid/Resources/Private/Partials/'],
        ] : [];
        $renderingContext = $this->get(RenderingContextFactory::class)->create($paths, $request);
        $renderingContext->getTemplatePaths()->setTemplateSource($case['template']);
        $view = new TemplateView($renderingContext);
        $view->assignMultiple($this->variables());
        try {
            $result = ['output' => self::encode($view->render())];
        } catch (\Throwable $e) {
            $result = ['error' => ['class' => get_class($e), 'code' => $e->getCode(), 'message' => $e->getMessage()]];
        }
        if (RecordingUriBuilder::$calls !== []) {
            $result['routeCalls'] = array_map(
                static fn(array $call): array => ['parameters' => self::encode($call['parameters'])] + $call,
                RecordingUriBuilder::$calls
            );
        }
        $effects = [];
        foreach ([
            'javaScripts' => $assetCollector->getJavaScripts(),
            'inlineJavaScripts' => $assetCollector->getInlineJavaScripts(),
            'styleSheets' => $assetCollector->getStyleSheets(),
            'inlineStyleSheets' => $assetCollector->getInlineStyleSheets(),
            'javaScriptModules' => $assetCollector->getJavaScriptModules(),
        ] as $name => $assets) {
            if ($assets !== []) {
                $effects[$name] = self::encode($assets);
            }
        }
        foreach (['headerData', 'footerData'] as $property) {
            $data = (new \ReflectionProperty(PageRenderer::class, $property))->getValue($pageRenderer);
            if ($data !== []) {
                $effects[$property] = array_values($data);
            }
        }
        $metaTagMarkup = [];
        foreach ($metaTags->getAllManagers() as $manager) {
            $rendered = $manager->renderAllProperties();
            if ($rendered !== '') {
                $metaTagMarkup[] = $rendered;
            }
        }
        if ($metaTagMarkup !== []) {
            $effects['metaTags'] = $metaTagMarkup;
        }
        $title = $this->get(RecordTitleProvider::class)->getTitle();
        if ($title !== '') {
            $effects['title'] = $title;
        }
        if ($effects !== []) {
            $result['effects'] = $effects;
        }
        $assetCollector->updateState($assetState);
        $pageRenderer->updateState($pageRendererState);
        $metaTags->updateState($metaTagState);
        $this->get(RecordTitleProvider::class)->setTitle('');
        foreach ($case['flashMessages'] ?? [] as [$queue]) {
            $flashMessageService->getMessageQueueByIdentifier($queue)->getAllMessagesAndFlush();
        }
        return $result;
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
        $connection = $this->getConnectionPool()->getConnectionByName('Default');
        $schema = [];
        foreach ($connection->executeQuery("SELECT sql FROM sqlite_master WHERE type = 'table' AND sql IS NOT NULL")->fetchFirstColumn() as $sql) {
            $schema[] = $sql;
        }
        $database = [];
        foreach (['pages', 'be_users', 'be_groups'] as $table) {
            $database[$table] = $connection->select(['*'], $table)->fetchAllAssociative();
        }
        $tables = array_keys($GLOBALS['TCA']);
        return [
            'projectPath' => Environment::getProjectPath(),
            'publicPath' => Environment::getPublicPath(),
            'labelsPath' => Environment::getLabelsPath(),
            'isCli' => Environment::isCli(),
            'execTime' => self::EXEC_TIME,
            'timezone' => date_default_timezone_get(),
            'nonce' => $this->get(RequestId::class)->nonce->value,
            'packages' => $packages,
            'site' => self::SITE,
            'schema' => $schema,
            'database' => $database,
            'tca' => $GLOBALS['TCA'],
            'tcaTables' => $tables,
            'confVars' => [
                'SYS' => [
                    'encryptionKey' => $GLOBALS['TYPO3_CONF_VARS']['SYS']['encryptionKey'],
                    'sitename' => $GLOBALS['TYPO3_CONF_VARS']['SYS']['sitename'],
                    'ddmmyy' => $GLOBALS['TYPO3_CONF_VARS']['SYS']['ddmmyy'],
                    'features' => $GLOBALS['TYPO3_CONF_VARS']['SYS']['features'],
                    'IconFactory' => $GLOBALS['TYPO3_CONF_VARS']['SYS']['IconFactory'],
                    'localization' => $GLOBALS['TYPO3_CONF_VARS']['SYS']['localization'] ?? [],
                ],
                'FE' => [
                    'cacheHash' => $GLOBALS['TYPO3_CONF_VARS']['FE']['cacheHash'] ?? [],
                    'versionNumberInFilename' => $GLOBALS['TYPO3_CONF_VARS']['FE']['versionNumberInFilename'] ?? false,
                    'hidePagesIfNotTranslatedByDefault' => $GLOBALS['TYPO3_CONF_VARS']['FE']['hidePagesIfNotTranslatedByDefault'] ?? false,
                    'enable_mount_pids' => $GLOBALS['TYPO3_CONF_VARS']['FE']['enable_mount_pids'] ?? true,
                ],
                'LANG' => $GLOBALS['TYPO3_CONF_VARS']['LANG'] ?? [],
            ],
        ];
    }

    private function variables(): array
    {
        return [
            'text' => 'Hello World',
            'html' => '<b>bold</b> & "quoted" \'single\'',
            'empty' => '',
            'zero' => 0,
            'one' => 1,
            'number' => 42,
            'negative' => -1024,
            'float' => 1234.5678,
            'smallFloat' => 0.005,
            'wholeFloat' => 12.0,
            'big' => 1234567890123,
            'numericString' => '1024',
            'floatString' => '12.5',
            'yes' => true,
            'no' => false,
            'nothing' => null,
            'list' => ['a', 'b', 'c'],
            'assoc' => ['first' => 'one', 'second' => 'two'],
            'timestamp' => 1700000000,
            'dateTime' => new \DateTime('@1700000000'),
            'dateImmutable' => new \DateTimeImmutable('2024-02-29 13:37:00', new \DateTimeZone('+02:00')),
            'dateUtc' => new \DateTime('2001-09-09 01:46:40', new \DateTimeZone('UTC')),
            'unicode' => 'Grüße aus Köln – äöü ß',
            'long' => 'Lorem ipsum dolor sit amet, consectetur adipiscing elit. Sed do eiusmod tempor incididunt ut labore.',
            'markup' => '<p>Lorem <b>ipsum</b> dolor &amp; sit <a href="#">amet</a>, consectetur</p><p>Second &auml; paragraph<br /> after break</p>',
            'entities' => 'Caf&eacute; &amp; &lt;tag&gt; &quot;q&quot; &#039;s&#039; &euro; &#8364; &nbsp;x',
            'arguments' => ['Alice', 3],
            'named' => ['name' => 'Alice'],
            'rows' => [
                'page' => ['uid' => 2, 'pid' => 1, 'title' => 'About', 'doktype' => 1, 'hidden' => 0],
                'pageHidden' => ['uid' => 3, 'pid' => 1, 'title' => 'Hidden', 'doktype' => 1, 'hidden' => 1],
                'pageRoot' => ['uid' => 1, 'pid' => 0, 'doktype' => 1, 'is_siteroot' => 1],
                'pageFolder' => ['uid' => 5, 'pid' => 1, 'doktype' => 254, 'module' => 'news'],
                'pageNavHide' => ['uid' => 6, 'pid' => 1, 'doktype' => 4, 'nav_hide' => 1],
                'pageScheduled' => ['uid' => 7, 'pid' => 1, 'doktype' => 1, 'starttime' => 1800000000, 'endtime' => 0],
                'pageExpired' => ['uid' => 8, 'pid' => 1, 'doktype' => 1, 'starttime' => 0, 'endtime' => 1600000000],
                'pageRestricted' => ['uid' => 9, 'pid' => 1, 'doktype' => 1, 'fe_group' => '1,2', 'extendToSubpages' => 1],
                'content' => ['uid' => 10, 'pid' => 1, 'CType' => 'text', 'hidden' => 0],
                'contentHidden' => ['uid' => 11, 'pid' => 1, 'CType' => 'textmedia', 'hidden' => 1, 't3ver_state' => 2],
                'item' => ['uid' => 1, 'kind' => 'a', 'hidden' => 0],
                'itemB' => ['uid' => 2, 'kind' => 'b', 'deleted' => 1],
                'itemMasked' => ['uid' => 3, 'kind' => 'special'],
                'itemArray' => ['uid' => 4, 'kind' => ['a', 'b']],
                'itemInt' => ['uid' => 5, 'kind' => 2],
                'itemUnregistered' => ['uid' => 6, 'kind' => 'unregistered', 'starttime' => 1900000000],
                'plain' => ['uid' => 1, 'title' => 'Plain', 'hidden' => 1],
                'typed' => ['uid' => 1, 'kind' => 'x'],
                'classes' => ['uid' => 1],
                'beUser' => ['uid' => 1, 'username' => 'admin', 'admin' => 1, 'disable' => 0],
            ],
        ];
    }

    private function recordIconCases(): \Generator
    {
        $rows = $this->variables()['rows'];
        foreach (['pages' => ['page', 'pageHidden', 'pageRoot', 'pageFolder', 'pageNavHide', 'pageScheduled', 'pageExpired', 'pageRestricted'],
            'tt_content' => ['content', 'contentHidden'],
            'tx_rustoracle_item' => ['item', 'itemB', 'itemMasked', 'itemArray', 'itemInt', 'itemUnregistered'],
            'tx_rustoracle_plain' => ['plain'], 'tx_rustoracle_typed' => ['typed', 'item'], 'tx_rustoracle_classes' => ['classes'],
            'be_users' => ['beUser'], 'be_groups' => ['classes'], 'sys_file' => ['classes'],
        ] as $table => $names) {
            foreach ($names as $name) {
                foreach (['small', 'large'] as $size) {
                    yield [$table, $rows[$name], $size];
                }
            }
        }
        $pageTypes = [1, 3, 4, 6, 7, 199, 254, 255, 12345];
        foreach ($pageTypes as $doktype) {
            foreach ([[], ['nav_hide' => 1], ['is_siteroot' => 1], ['content_from_pid' => 4], ['content_from_pid' => 4, 'is_siteroot' => 1], ['content_from_pid' => 4, 'nav_hide' => 1], ['module' => 'shop'], ['hidden' => 1, 'starttime' => 1800000000], ['endtime' => 1900000000], ['fe_group' => '-2'], ['deleted' => 1], ['extendToSubpages' => '1']] as $extra) {
                yield ['pages', ['uid' => 100, 'pid' => 1, 'doktype' => $doktype] + $extra, 'small'];
            }
        }
        foreach (['text', 'textmedia', 'image', 'list', 'html', 'div', 'shortcut', 'menu_pages', 'header', 'unknown'] as $ctype) {
            yield ['tt_content', ['uid' => 200, 'pid' => 1, 'CType' => $ctype], 'small'];
        }
        yield ['not_a_table', ['uid' => 1], 'small'];
    }

    /**
     * The template snippets: group, contexts, template and what the port does not support.
     */
    private function caseDefinitions(): \Generator
    {
        $all = ['none', 'fe', 'fe-de', 'fe-fr', 'fe-user', 'be-admin', 'be-editor'];
        $languages = ['none', 'fe', 'fe-de', 'fe-fr', 'be-admin', 'be-editor'];
        $define = static function (string $group, array $contexts, array $templates, array $extra = []): \Generator {
            foreach ($templates as $template) {
                if (str_contains($template, '<be:') || str_contains($template, '{be:')) {
                    $template = '{namespace be=TYPO3\\CMS\\Backend\\ViewHelpers}' . $template;
                }
                yield ['group' => $group, 'contexts' => $contexts, 'template' => $template] + $extra;
            }
        };

        yield from $this->minedCases();

        // f:translate
        $ll = 'LLL:EXT:rust_oracle_fluid/Resources/Private/Language/locallang.xlf';
        yield from $define('translate', $languages, [
            '<f:translate key="' . $ll . ':hello" />',
            '<f:translate key="rust_oracle_fluid.messages:hello" />',
            '<f:translate key="LLL:rust_oracle_fluid.messages:hello" />',
            '<f:translate key="hello" extensionName="RustOracleFluid" />',
            '<f:translate key="hello" extensionName="rust_oracle_fluid" />',
            '<f:translate key="hello" domain="rust_oracle_fluid.messages" />',
            '<f:translate id="' . $ll . ':hello" />',
            '<f:translate key="' . $ll . ':greeting" arguments="{arguments}" />',
            '<f:translate key="' . $ll . ':greeting" arguments="{0: \'Bob\'}" />',
            '<f:translate key="' . $ll . ':html" />',
            '{f:translate(key: \'' . $ll . ':html\')}',
            '<f:translate key="' . $ll . ':onlyEnglish" />',
            '<f:translate key="' . $ll . ':empty" default="fallback" />',
            '<f:translate key="' . $ll . ':percent" arguments="{0: \'it\'}" />',
            '<f:translate key="' . $ll . ':missing" />',
            '<f:translate key="' . $ll . ':missing" default="Default text" />',
            '<f:translate key="' . $ll . ':missing">Child default</f:translate>',
            '<f:translate key="' . $ll . ':missing" default="Hi %s" arguments="{0: \'there\'}" />',
            '<f:translate key="' . $ll . ':hello" languageKey="de" />',
            '<f:translate key="' . $ll . ':hello" languageKey="fr" />',
            '<f:translate key="' . $ll . ':hello" languageKey="default" />',
            '<f:translate key="' . $ll . ':overridden" extensionName="RustOracleFluid" />',
            '<f:translate key="overridden" extensionName="RustOracleFluid" />',
            '<f:translate key="missing" default="Only default" />',
            '<f:translate key="missing">Only children</f:translate>',
            '<f:translate key="missing" />',
            '<f:translate key="" />',
            '<f:translate />',
            '<f:translate key="unknown.domain:key" default="Unknown domain" />',
            '<f:translate key="core.messages:labels.path" />',
            '<f:translate key="LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.path" />',
            '<f:translate key="LLL:EXT:backend/Resources/Private/Language/locallang.xlf:missing" default="x" />',
            '<f:translate key="LLL:EXT:nonexisting/Resources/Private/Language/locallang.xlf:key" default="Nonexisting" />',
            '<f:translate key="LLL:EXT:nonexisting" default="No path" />',
            '<f:translate key="LLL:broken" default="Broken" />',
            '<f:translate key="hello" extensionName="RustOracleFluid" arguments="{0: 1}" />',
        ]);
        yield from $define('translate named', ['none', 'fe'], [
            '<f:translate key="missing" default="Hi {name}" arguments="{named}" />',
        ], ['unsupported' => true]);

        // f:format.bytes
        $bytes = [];
        foreach (['0', '1', '1023', '1024', '1536', '1048576', '1073741824', '-5', '1.5', 'text', '1e12', '{big}', '{float}', '{numericString}', '{nothing}'] as $value) {
            $bytes[] = '<f:format.bytes value="' . $value . '" />';
            $bytes[] = '<f:format.bytes value="' . $value . '" decimals="2" decimalSeparator="," thousandsSeparator="." />';
        }
        $bytes[] = '<f:format.bytes value="2048" units="b,kb" />';
        $bytes[] = '<f:format.bytes value="2048" units="" />';
        $bytes[] = '<f:format.bytes value="12345678" units="B, KiB ,MiB" decimals="3" />';
        $bytes[] = '{number -> f:format.bytes()}';
        $bytes[] = '<f:format.bytes>4096</f:format.bytes>';
        yield from $define('format.bytes', ['none', 'fe-de', 'be-editor'], $bytes);

        // f:format.currency
        $currency = [];
        foreach (['0', '1', '-1', '123.456', '1234567.891', '0.005', '12', 'text', '', '{float}', '{wholeFloat}', '{nothing}', '{negative}'] as $value) {
            $currency[] = '<f:format.currency>' . $value . '</f:format.currency>';
            $currency[] = '<f:format.currency currencySign="€" decimalSeparator="." thousandsSeparator="," prependCurrency="true">' . $value . '</f:format.currency>';
            $currency[] = '<f:format.currency currencySign="$" separateCurrency="false" decimals="0" useDash="true">' . $value . '</f:format.currency>';
        }
        $currency[] = '<f:format.currency useDash="true" decimalSeparator="">5</f:format.currency>';
        $currency[] = '<f:format.currency decimals="3" useDash="true">5</f:format.currency>';
        yield from $define('format.currency', ['none'], $currency);

        // f:format.date
        $dates = [];
        foreach (['{timestamp}', '{dateTime}', '{dateImmutable}', '{dateUtc}', '1700000000', '@1700000000', '2024-01-15', '2024-01-15 10:30:00', '2024-01-15T10:30:00+02:00', '2024-01-15 10:30:00 UTC', 'now', 'today', 'tomorrow', '+1 day', '-2 hours', '3 weeks ago', '', ' 1700000000 ', '{zero}', '{one}'] as $date) {
            $dates[] = '<f:format.date>' . $date . '</f:format.date>';
            $dates[] = '<f:format.date format="Y-m-d H:i:s T e P U">' . $date . '</f:format.date>';
            $dates[] = '<f:format.date format="D, d M Y H:i:s O" timezone="+05:30">' . $date . '</f:format.date>';
        }
        foreach (['d.m.Y', 'l jS \o\f F Y h:i:s A', 'N w z t L o W', 'G g a B u v', 'c r', '\\Y\\m\\d', 'y n j'] as $format) {
            $dates[] = '<f:format.date format="' . $format . '">1700000000</f:format.date>';
            $dates[] = '<f:format.date format="' . $format . '" date="{dateImmutable}" />';
        }
        $dates[] = '<f:format.date date="+1 week" base="2024-01-01" format="Y-m-d" />';
        $dates[] = '<f:format.date date="+1 week" base="{dateTime}" format="Y-m-d" />';
        $dates[] = '<f:format.date date="+1 week" base="1600000000" format="Y-m-d" />';
        $dates[] = '<f:format.date date="{nothing}" />';
        $dates[] = '{timestamp -> f:format.date(format: \'Y\')}';
        $dates[] = '<f:format.date format="Y-m-d H:i" timezone="UTC">{dateImmutable}</f:format.date>';
        $dates[] = '<f:format.date format="Y-m-d H:i" timezone="-03:00">{dateTime}</f:format.date>{dateTime -> f:format.date(format: \'H:i P\')}';
        yield from $define('format.date', ['none'], $dates);
        // Zones that change their clocks, one west of UTC, around both changes
        foreach (['Europe/Berlin' => [1774746000, 1792890000], 'America/New_York' => [1772953200, 1793512800]] as $zone => $changes) {
            $dates = ['<f:format.date format="Y-m-d H:i:s T e">{dateTime}</f:format.date>', '<f:format.date format="Y-m-d H:i:s T e">{dateImmutable}</f:format.date>'];
            foreach ($changes as $change) {
                $day = (new \DateTimeImmutable('@' . $change))->setTimezone(new \DateTimeZone($zone))->format('Y-m-d');
                foreach ([(string)($change - 1), (string)$change, (string)($change + 3600), $day, $day . ' 01:30:00', $day . ' 02:30:00', $day . 'T03:30:00+00:00'] as $date) {
                    $dates[] = '<f:format.date format="Y-m-d H:i:s T I U">' . $date . '</f:format.date>';
                    $dates[] = '<f:format.date format="H:i T" timezone="Australia/Lord_Howe">' . $date . '</f:format.date>';
                    $dates[] = '<f:format.date pattern="dd.MM.yyyy HH:mm" locale="de-DE">' . $date . '</f:format.date>';
                }
                $dates[] = '<f:format.date date="+1 day" base="' . ($change - 80000) . '" format="Y-m-d H:i:s T" />';
                $dates[] = '<f:format.date date="+3 hours" base="' . ($change - 3000) . '" format="Y-m-d H:i:s T" />';
            }
            yield from $define('format.date in ' . $zone, ['none'], $dates, ['timezone' => $zone]);
        }
        yield from $define('format.date', ['none'], ['<f:format.date timezone="Europe/Berlin" format="H:i T e">1700000000</f:format.date>']);
        yield from $define('format.date unsupported', ['none'], [
            '<f:format.date format="%d. %B %Y">1700000000</f:format.date>',
            '<f:format.date pattern="dd. MMMM yyyy" locale="de-DE">1700000000</f:format.date>',
            '<f:format.date>next monday</f:format.date>',
            '<f:format.date>invalid date string</f:format.date>',
        ], ['unsupported' => true]);

        // f:format.crop
        $crop = [];
        foreach (['{long}', '{markup}', '{unicode}', 'Short', '{entities}', '<a href="#">Link text that is long</a> and more text here', 'One  two   three', 'Wordwithoutanyspaces andmore'] as $text) {
            foreach (['5', '10', '20', '-10', '0', '1000'] as $max) {
                $crop[] = '<f:format.crop maxCharacters="' . $max . '">' . $text . '</f:format.crop>';
                $crop[] = '<f:format.crop maxCharacters="' . $max . '" respectWordBoundaries="false" append="...">' . $text . '</f:format.crop>';
                $crop[] = '<f:format.crop maxCharacters="' . $max . '" respectHtml="false">' . $text . '</f:format.crop>';
            }
        }
        $crop[] = '{long -> f:format.crop(maxCharacters: 12, append: \' [more]\')}';
        yield from $define('format.crop', ['none'], $crop);

        // f:format.htmlentities / htmlentitiesDecode / padding
        $entities = [];
        foreach (['{html}', '{unicode}', '{entities}', '{markup}', '{number}', '{nothing}', '{list}', 'plain'] as $value) {
            $entities[] = '<f:format.htmlentities>' . $value . '</f:format.htmlentities>';
            $entities[] = '<f:format.htmlentities keepQuotes="true" doubleEncode="false">' . $value . '</f:format.htmlentities>';
            $entities[] = '<f:format.htmlentitiesDecode>' . $value . '</f:format.htmlentitiesDecode>';
            $entities[] = '<f:format.htmlentitiesDecode keepQuotes="true">' . $value . '</f:format.htmlentitiesDecode>';
            $entities[] = '{' . trim($value, '{}') . ' -> f:format.htmlentities(value: ' . $value . ')}';
        }
        $entities[] = '<f:format.htmlentities encoding="UTF-8">{html}</f:format.htmlentities>';
        yield from $define('format.entities', ['none'], array_filter($entities, static fn(string $t): bool => !str_contains($t, '{plain ->')));
        $padding = [];
        foreach (['abc', '{unicode}', '', '{number}'] as $value) {
            foreach (['10', '2', '-1', '25'] as $length) {
                foreach (['right', 'left', 'both', 'invalid'] as $type) {
                    $padding[] = '<f:format.padding padLength="' . $length . '" padType="' . $type . '" padString="-=">' . $value . '</f:format.padding>';
                }
            }
        }
        $padding[] = '<f:format.padding padLength="8" padString="">abc</f:format.padding>';
        $padding[] = '<f:format.padding padLength="8" padString="ä">ö</f:format.padding>';
        yield from $define('format.padding', ['none'], $padding);

        // f:format.html
        yield from $define('format.html backend', ['be-admin'], ['<f:format.html>{markup}</f:format.html>']);
        yield from $define('format.html', ['none', 'fe'], ['<f:format.html>{markup}</f:format.html>'], ['unsupported' => true]);

        // core:icon
        $icons = [];
        foreach (['actions-add', 'actions-document-new', 'spinner-circle', 'default-not-found', 'does-not-exist', 'flags-de', 'rust-oracle-svg', 'rust-oracle-bitmap', 'rust-oracle-bitmap-missing', 'rust-oracle-sprite', 'rust-oracle-spinning', 'rust-oracle-quote"&<', 'actions-view-go-back', 'actions-arrow-down-end'] as $identifier) {
            $icons[] = '<core:icon identifier="' . htmlspecialchars($identifier) . '" />';
            $icons[] = '<core:icon identifier="' . htmlspecialchars($identifier) . '" size="large" state="disabled" overlay="overlay-hidden" title="A &quot;title&quot;" />';
        }
        foreach (['default', 'small', 'medium', 'large', 'mega', 'overlay', 'huge'] as $size) {
            $icons[] = '<core:icon identifier="actions-add" size="' . $size . '" />';
        }
        foreach (['default', 'disabled', 'broken', ''] as $state) {
            $icons[] = '<core:icon identifier="actions-add" state="' . $state . '" />';
        }
        foreach (['overlay-hidden', 'overlay-missing', '0', '', 'rust-oracle-bitmap', 'unknown-overlay'] as $overlay) {
            $icons[] = '<core:icon identifier="actions-add" overlay="' . $overlay . '" />';
        }
        $icons[] = '<core:icon identifier="actions-add" alternativeMarkupIdentifier="inline" />';
        $icons[] = '<core:icon identifier="rust-oracle-bitmap" alternativeMarkupIdentifier="inline" />';
        $icons[] = '<core:icon identifier="rust-oracle-bitmap-missing" alternativeMarkupIdentifier="inline" />';
        $icons[] = '<core:icon identifier="actions-add" alternativeMarkupIdentifier="other" />';
        $icons[] = '<core:icon identifier="actions-add" title="First" /><core:icon identifier="actions-add" />';
        $icons[] = '<core:icon identifier="actions-add" title="0" />';
        $icons[] = '{core:icon(identifier: \'actions-check\', size: \'medium\')}';
        $icons[] = '<core:icon />';
        yield from $define('core:icon', ['none', 'fe', 'be-admin'], $icons);
        yield from $define('core:icon unsupported', ['be-admin'], [
            '<core:icon identifier="rust-oracle-svg" alternativeMarkupIdentifier="inline" />',
        ], ['unsupported' => true]);

        // core:iconForRecord
        $recordIcons = [];
        foreach (['pages' => ['page', 'pageHidden', 'pageRoot', 'pageFolder', 'pageNavHide', 'pageScheduled', 'pageExpired', 'pageRestricted'], 'tt_content' => ['content', 'contentHidden'], 'tx_rustoracle_item' => ['item', 'itemB', 'itemMasked', 'itemArray', 'itemInt', 'itemUnregistered'], 'tx_rustoracle_plain' => ['plain'], 'tx_rustoracle_typed' => ['typed'], 'tx_rustoracle_classes' => ['classes'], 'be_users' => ['beUser']] as $table => $rows) {
            foreach ($rows as $row) {
                $recordIcons[] = '<core:iconForRecord table="' . $table . '" row="{rows.' . $row . '}" />';
            }
        }
        $recordIcons[] = '<core:iconForRecord table="pages" record="{rows.page}" size="medium" />';
        $recordIcons[] = '<core:iconForRecord table="pages" row="{rows.page}" record="{rows.page}" />';
        $recordIcons[] = '<core:iconForRecord table="pages" />';
        $recordIcons[] = '<core:iconForRecord row="{rows.page}" />';
        $recordIcons[] = '<core:iconForRecord table="" row="{rows.page}" />';
        $recordIcons[] = '<core:iconForRecord table="unknown_table" row="{rows.page}" />';
        $recordIcons[] = '<core:iconForRecord table="pages" row="{rows.page}" size="wrong" />';
        $recordIcons[] = '<core:iconForRecord table="pages" row="{rows.page}" alternativeMarkupIdentifier="inline" />';
        $recordIcons[] = '<core:iconForRecord table="pages" row="{text}" />';
        yield from $define('core:iconForRecord', ['none', 'be-admin'], $recordIcons);
        yield from $define('core:iconForResource', ['be-admin'], ['<core:iconForResource resource="{text}" />', '<core:iconForResource />']);
        yield from $define('core:normalizedUrl', ['none', 'fe', 'be-admin'], [
            '<core:normalizedUrl pathOrUrl="EXT:rust_oracle_fluid/Resources/Public/Icons/item.svg" />',
            '{core:normalizedUrl(pathOrUrl: \'https://example.org/image.png\')}',
            '<core:normalizedUrl>EXT:core/Resources/Public/Icons/Extension.svg</core:normalizedUrl>',
            '<core:normalizedUrl pathOrUrl="EXT:rust_oracle_fluid/Resources/Private/Language/locallang.xlf" />',
            '<core:normalizedUrl pathOrUrl="EXT:unknown/file.png" />',
        ]);

        // f:be.infobox
        $infobox = [];
        foreach (['-2', '-1', '0', '1', '2', '3', '{nothing}'] as $state) {
            $infobox[] = '<f:be.infobox title="Title &amp; more" state="' . $state . '">Message <b>body</b></f:be.infobox>';
        }
        $infobox[] = '<f:be.infobox message="Plain message" />';
        $infobox[] = '<f:be.infobox title="Without icon" disableIcon="true">Body</f:be.infobox>';
        $infobox[] = '<f:be.infobox title="Custom icon" iconName="actions-heart" state="1">Body</f:be.infobox>';
        $infobox[] = '<f:be.infobox>{html}</f:be.infobox>';
        $infobox[] = '<f:be.infobox state="{f:constant(name: \'TYPO3\\\\CMS\\\\Core\\\\Type\\\\ContextualFeedbackSeverity::ERROR\')}">Enum</f:be.infobox>';
        yield from $define('f:be.infobox', ['none', 'be-admin'], $infobox);

        // Security and feature
        $conditions = [];
        foreach ([
            'f:security.ifAuthenticated' => '',
            'f:security.ifHasRole' => ' role="3"',
            'f:security.ifHasRole' => ' role="VIP"',
            'f:be.security.ifAuthenticated' => '',
        ] as $tag => $attributes) {
            $conditions[] = '<' . $tag . $attributes . '>yes</' . $tag . '>';
            $conditions[] = '<' . $tag . $attributes . '><f:then>then</f:then><f:else>else</f:else></' . $tag . '>';
            $conditions[] = '{' . $tag . '(' . ltrim(str_replace(['="', '"'], [': \'', '\''], $attributes)) . ($attributes === '' ? '' : ', ') . 'then: \'T\', else: \'E\')}';
        }
        foreach (['3', '5', '4', 'Members', 'members', 'VIP', '-2', '0', ''] as $role) {
            $conditions[] = '<f:security.ifHasRole role="' . $role . '">yes<f:else>no</f:else></f:security.ifHasRole>';
        }
        foreach (['1', '2', 'Editors', 'editors', '', '0'] as $role) {
            $conditions[] = '<f:be.security.ifHasRole role="' . $role . '">yes<f:else>no</f:else></f:be.security.ifHasRole>';
        }
        $conditions[] = '<f:be.security.ifHasRole>yes<f:else>no</f:else></f:be.security.ifHasRole>';
        foreach (['rustOracleEnabled', 'rustOracleDisabled', 'unknownFeature'] as $feature) {
            $conditions[] = '<f:feature name="' . $feature . '">on<f:else>off</f:else></f:feature>';
        }
        yield from $define('security', ['none', 'fe', 'fe-user', 'be-admin', 'be-editor'], $conditions);
        yield from $define('f:security.nonce', ['fe', 'be-admin'], [
            '<f:security.nonce />',
            '<f:security.nonce directive="script-src-elem" />',
            '<f:security.nonce directive="style-src" scope="static" />',
            '{f:security.nonce(directive: \'unknown\')}',
        ]);

        // Assets and page data
        yield from $define('f:asset', ['fe', 'be-admin'], [
            '<f:asset.css identifier="main" href="EXT:rust_oracle_fluid/Resources/Public/Css/inline.css" media="print" />',
            '<f:asset.css identifier="inline">.a { color: red; } <b>&amp;</b></f:asset.css>',
            '<f:asset.css identifier="file" href="EXT:rust_oracle_fluid/Resources/Public/Css/inline.css" inline="true" />',
            '<f:asset.css identifier="prio" href="/style.css" priority="true" disabled="true" csp="false" data="{foo: \'bar\'}" />',
            '<f:asset.css identifier="empty"></f:asset.css>',
            '<f:asset.css identifier="attrs" href="/a.css" additionalAttributes="{title: \'A &amp; B\', crossorigin: \'anonymous\'}" useNonce="true" />',
            '<f:asset.script identifier="main" src="EXT:rust_oracle_fluid/Resources/Public/JavaScript/inline.js" async="true" defer="1" />',
            '<f:asset.script identifier="inline">alert("&lt;x&gt;");</f:asset.script>',
            '<f:asset.script identifier="file" src="EXT:rust_oracle_fluid/Resources/Public/JavaScript/inline.js" inline="true" nomodule="true" />',
            '<f:asset.script identifier="missing" src="EXT:rust_oracle_fluid/Resources/Public/JavaScript/missing.js" inline="true" />',
            '<f:asset.script identifier="typed" src="/app.js" type="module" priority="1" csp="1" />',
            '<f:asset.module identifier="@typo3/backend/modal.js" />',
            '<f:asset.css identifier="twice" href="/one.css" /><f:asset.css identifier="twice" href="/two.css" title="second" />',
            '<f:asset.styleAttr value=" color: red; " csp="false" />',
            '<f:asset.css />',
        ]);
        yield from $define('f:asset unsupported', ['fe'], [
            '<f:asset.styleAttr value="color: red;" />',
        ], ['unsupported' => true]);
        yield from $define('f:page', ['fe'], [
            '<f:page.headerData><link rel="preload" href="/a.woff2"></f:page.headerData>',
            '<f:page.footerData><script>x()</script></f:page.footerData><f:page.footerData><script>x()</script></f:page.footerData>',
            '<f:page.title>Record &amp; title</f:page.title>',
            '<f:page.title>{nothing}</f:page.title>',
            '<f:page.meta property="description">A description</f:page.meta>',
            '<f:page.meta property="og:title">OG &amp; title</f:page.meta><f:page.meta property="og:image" subProperties="{width: 400, height: 300}">https://example.com/a.png</f:page.meta>',
            '<f:page.meta property="robots" replace="true">noindex</f:page.meta>',
            '<f:page.meta property="custom" type="http-equiv">value</f:page.meta>',
            '<f:page.meta property="description"></f:page.meta>',
        ]);

        // Links and URIs
        $external = [];
        foreach (['example.com', 'https://example.com/a?b=c&d=e', 'http://example.com', '//example.com/x', 'mailto:a@example.com', 'example.com:8080/path', 'localhost:80', 'ftp://files.example.com', '/relative/path', 'javascript:alert(1)', '', 'a b', 'host:123456'] as $uri) {
            $external[] = '<f:link.external uri="' . $uri . '">Link</f:link.external>';
            $external[] = '<f:uri.external uri="' . $uri . '" />';
            $external[] = '<f:link.external uri="' . $uri . '" defaultScheme="" target="_blank" class="ext">{html}</f:link.external>';
        }
        $external[] = '<f:link.external uri="example.com" defaultScheme="ftp" data="{a: 1}" aria="{label: \'L\'}" />';
        yield from $define('external links', ['none'], $external);
        $email = [];
        foreach (['user@example.com', ' spaced@example.com ', 'a+b@example.com', ''] as $address) {
            $email[] = '<f:link.email email="' . $address . '" />';
            $email[] = '<f:link.email email="' . $address . '" subject="Hello &amp; welcome" cc="cc@example.com" bcc="b@x.y" body="Line one%20and two" class="mail">Write us</f:link.email>';
        }
        yield from $define('f:link.email', ['none', 'be-admin'], $email);
        yield from $define('f:link.email frontend', ['fe'], ['<f:link.email email="user@example.com" />'], ['unsupported' => true]);
        $pages = [];
        foreach (['', ' pageUid="2"', ' pageUid="6"', ' pageUid="3"', ' pageUid="4"', ' pageUid="5"', ' pageUid="999"', ' pageUid="2" absolute="1"', ' pageUid="6" section="top"', ' pageUid="2" section="15"', ' pageUid="6" additionalParams="{foo: \'bar\', list: {0: 1}}"', ' pageUid="6" pageType="99"', ' pageUid="6" noCache="1"', ' pageUid="1"', ' pageUid="7"'] as $arguments) {
            $pages[] = '<f:uri.page' . $arguments . ' />';
            $pages[] = '<f:link.page' . $arguments . ' class="nav">Go</f:link.page>';
        }
        yield from $define('page links', ['fe', 'fe-de', 'fe-fr', 'fe-user', 'be-admin'], $pages);
        yield from $define('page links without request', ['none'], ['<f:uri.page pageUid="2" />', '<f:link.page pageUid="2">x</f:link.page>']);
        yield from $define('page links with language', ['fe', 'fe-de', 'fe-fr'], [
            '<f:uri.page pageUid="2" language="1" />',
            '<f:uri.page pageUid="2" language="2" absolute="1" />',
            '<f:uri.page pageUid="6" language="0" />',
            '<f:uri.page pageUid="2" language="5" />',
            '<f:uri.page pageUid="8" language="current" />',
            '<f:link.page pageUid="7" language="0">x</f:link.page>',
        ]);
        yield from $define('page links unsupported', ['fe'], [
            '<f:uri.page pageUid="2" addQueryString="untrusted" />',
            '<f:link.page pageUid="2" additionalParams="{L: 1}">x</f:link.page>',
        ], ['unsupported' => true]);
        yield from $define('backend page links', ['be-admin', 'be-editor'], [
            '<f:uri.page pageUid="2" language="1" />',
            '<f:uri.page pageUid="2" addQueryString="1" additionalParams="{foo: \'bar\'}" />',
            '<f:uri.page addQueryString="1" argumentsToBeExcludedFromQueryString="{0: \'lang\'}" />',
            '<f:uri.page additionalParams="{route: \'unknown_route\'}" section="s" />',
            '<f:link.page additionalParams="{route: \'unknown_route\'}">Unlinked</f:link.page>',
            '<f:uri.page additionalParams="{route: \'record_edit\', token: \'x\'}" absolute="1" />',
        ]);
        yield from $define('typolink', ['fe'], [
            '<f:link.typolink parameter="2">Typolink</f:link.typolink>',
            '<f:uri.typolink parameter="https://example.org" />',
        ], ['unsupported' => true]);
        yield from $define('typolink empty', ['none', 'fe'], [
            '<f:uri.typolink parameter="" />',
            '<f:uri.typolink parameter="{nothing}" />',
        ]);
        yield from $define('typolink parameters', ['fe'], [
            '<f:uri.typolink parameter="2" />',
            '<f:uri.typolink parameter="t3://page?uid=6" />',
            '<f:uri.typolink parameter="6,99" />',
            '<f:uri.typolink parameter="6 _blank" />',
            '<f:uri.typolink parameter="t3://page?uid=6#c12" absolute="1" />',
        ]);
        yield from $define('backend routes', ['be-admin', 'be-editor'], [
            '<f:be.uri route="web_layout" />',
            '<f:be.uri route="web_layout" parameters="{id: 6, foo: {bar: \'baz\'}}" />',
            '<f:be.uri route="login" referenceType="url" />',
            '<f:be.uri route="does_not_exist" />',
            '<f:be.link route="web_layout" parameters="{id: 1}" class="btn" title="Page &amp; Layout">Layout</f:be.link>',
            '<f:be.link route="record_edit" parameters="{edit: {pages: {1: \'edit\'}}}" referenceType="url">Edit</f:be.link>',
            '<be:moduleLink route="web_list" arguments="{id: 1}" />',
            '<be:moduleLink route="web_list" query="id=3&amp;table=pages&amp;x[y]=1" currentUrlParameterName="returnUrl" />',
            '<be:moduleLink route="web_list" arguments="{returnUrl: \'/given\'}" currentUrlParameterName="returnUrl" />',
            '<be:uri.editRecord uid="1" table="pages" />',
            '<be:uri.editRecord uid="3" table="tt_content" fields="header, bodytext" module="web_layout" returnUrl="/back" />',
            '<be:uri.editRecord uid="0" table="pages" />',
            '<be:link.editRecord uid="1" table="pages" class="edit">Edit</be:link.editRecord>',
            '<be:link.editRecord uid="1" table="pages" contextual="1">Edit</be:link.editRecord>',
            '<be:link.editRecord uid="-1" table="pages">Edit</be:link.editRecord>',
            '<be:uri.newRecord pid="1" table="pages" />',
            '<be:uri.newRecord uid="-5" table="tt_content" defaultValues="{tt_content: {CType: \'text\'}}" />',
            '<be:uri.newRecord uid="5" table="tt_content" />',
            '<be:uri.newRecord uid="-5" pid="3" table="tt_content" />',
            '<be:link.newRecord table="pages" returnUrl="/back">New</be:link.newRecord>',
            '<be:link.newRecord uid="-2" table="pages" module="web_list">New</be:link.newRecord>',
            '<be:link.documentation identifier="t3tsref:cobj-text">Docs</be:link.documentation>',
            '<be:link.documentation identifier="bad@id">Docs</be:link.documentation>',
        ]);
        yield from $define('f:be.menus', ['be-admin'], [
            '<f:be.menus.actionMenu><f:be.menus.actionMenuItemGroup label="Group &amp; Co"></f:be.menus.actionMenuItemGroup>text</f:be.menus.actionMenu>',
            '<f:be.menus.actionMenuItem label="L" controller="C" action="a" />',
        ]);

        // Resources
        yield from $define('resources', ['none', 'fe', 'be-admin'], [
            '<f:uri.resource path="EXT:rust_oracle_fluid/Resources/Public/Icons/item.svg" />',
            '<f:uri.resource path="EXT:rust_oracle_fluid/Resources/Public/Icons/item.svg" useCacheBusting="false" />',
            '<f:uri.resource path="EXT:rust_oracle_fluid/Resources/Public/Icons/item.svg" absolute="true" />',
            '<f:uri.resource path="Icons/item.svg" extensionName="RustOracleFluid" />',
            '<f:uri.resource path="/Icons/item.svg" extensionName="rust_oracle_fluid" />',
            '<f:uri.resource path="Icons/item.svg" />',
            '<f:uri.resource />',
            '<f:uri.resource path="https://cdn.example.com/lib.js" />',
            '<f:uri.resource path="EXT:rust_oracle_fluid/Resources/Private/Language/locallang.xlf" />',
            '<f:uri.resource path="EXT:missing_ext/Resources/Public/x.css" />',
            '<f:uri.resource resource="{f:resource(identifier: \'EXT:rust_oracle_fluid/Resources/Public/Icons/item.png\')}" />',
            '{f:resource(identifier: \'EXT:rust_oracle_fluid/Resources/Public/Icons/item.png\') -> f:uri.resource()}',
            '<f:uri.resource path="PKG:typo3tests/rust-oracle-fluid:Resources/Public/Icons/item.svg" />',
        ]);

        // Flash messages
        yield from $define('f:flashMessages', ['none', 'fe', 'be-admin'], [
            '<f:flashMessages queueIdentifier="oracle" />',
            '<f:flashMessages queueIdentifier="empty" />',
            '<f:flashMessages />',
        ], ['flashMessages' => [['oracle', 'Saved <b>successfully</b>', 'Done &', 0], ['oracle', 'Second', '', 2], ['oracle', 'Notice', 'Note', -2]]]);
        yield from $define('f:flashMessages as', ['be-admin'], [
            '<f:flashMessages queueIdentifier="oracle" as="messages"><f:for each="{messages}" as="m">[{m.title}|{m.message}]</f:for></f:flashMessages>{messages}',
        ], ['flashMessages' => [['oracle', 'One', 'T1', 1], ['oracle', 'Two', '', -1]]]);

        // Forms
        yield from $define('f:form', ['none', 'fe', 'be-admin'], [
            '<f:form.button>Send</f:form.button>',
            '<f:form.button name="action" value="save" type="button" class="btn">Save &amp; close</f:form.button>',
            '<f:form.submit value="Go" />',
            '<f:form.submit name="submit" value="Go" data="{x: 1}" />',
            '<f:form.password name="pw" value="secret" />',
            '<f:form.password name="pw" respectSubmittedDataValue="true" />',
            '<f:form.hidden name="h" value="v" respectSubmittedDataValue="false" />',
            '<f:form.hidden name="h" value="v" />',
            '<f:form.upload name="file" />',
            '<f:form.upload name="files" multiple="multiple" />',
            '<f:form.textfield name="t" value="x" />',
            '<f:form.textarea name="t">x</f:form.textarea>',
            '<f:form.checkbox name="c" value="1" />',
            '<f:form.radio name="r" value="1" />',
            '<f:form.select.option value="1">One</f:form.select.option>',
            '<f:form.select.option value="" selected="true">Empty</f:form.select.option>',
            '<f:form.select.option>Child value</f:form.select.option>',
            '<f:form.select.optgroup label="Group" disabled="true"><f:form.select.option value="a">A</f:form.select.option></f:form.select.optgroup>',
            '<f:form action="save">content</f:form>',
            '<f:form.button name="b" />{f:form.submit(name: \'s\', value: \'v\')}',
        ]);
        yield from $define('f:form unsupported', ['fe'], [
            '<f:form.select name="s" options="{a: \'A\'}" />',
            '<f:form.countrySelect name="c" />',
        ], ['unsupported' => true]);

        // Render, cObject, debug and other ViewHelpers
        yield from $define('f:render', ['none', 'fe'], [
            '<f:render partial="Card" arguments="{title: text}" />',
            '<f:render partial="Card" section="Inner" arguments="{title: \'Inner title\'}" debug="false" />',
            '<f:render section="Local" arguments="{x: 1}" /><f:section name="Local">local {x}</f:section>',
            '<f:render partial="Missing" optional="1" default="fallback" />',
        ], ['paths' => true]);
        yield from $define('f:cObject', ['none', 'fe', 'be-admin'], [
            '<f:cObject typoscriptObjectPath="lib.missing" />',
            '<f:cObject typoscriptObjectPath="missing.text" />',
            '<f:cObject typoscriptObjectPath="lib" />',
        ], ['unsupported' => ['be-admin']]);
        yield from $define('f:cObject rendering', ['fe'], [
            '<f:cObject typoscriptObjectPath="lib.text" />',
            '<f:cObject typoscriptObjectPath="lib.text" data="{text}" />',
        ], ['unsupported' => true]);
        yield from $define('backend ViewHelpers', ['none', 'be-admin', 'be-editor'], [
            '<be:avatar />',
            '<be:avatar backendUser="1" size="24" showIcon="true" />',
            '<be:avatar backendUser="2" />',
            '<be:avatar backendUser="999" />',
            '{be:type.isArray(value: list)}',
            '{be:type.isArray(value: text)}',
            '<be:type.isArray value="{assoc}" />',
            '<be:toolbar.attributes class="{text}" />',
            '<be:toolbar.ifHasDropdown class="{text}">yes<f:else>no</f:else></be:toolbar.ifHasDropdown>',
        ]);
        yield from $define('backend ViewHelpers unsupported', ['be-admin'], [
            '<be:avatar backendUser="3" />',
        ], ['unsupported' => true]);
        yield from $define('unported ViewHelpers', ['fe', 'be-admin'], [
            '<f:debug>{text}</f:debug>',
            '<f:debug inline="1" title="T">{list}</f:debug>',
            '<f:image src="EXT:rust_oracle_fluid/Resources/Public/Icons/item.png" alt="x" />',
            '<f:uri.image src="EXT:rust_oracle_fluid/Resources/Public/Icons/item.png" />',
            '<f:media file="{text}" />',
            '<f:sanitize.html><p onclick="x">ok</p><script>bad()</script></f:sanitize.html>',
            '<f:transform.html>{markup}</f:transform.html>',
            '<f:link.action action="show">x</f:link.action>',
            '<f:uri.action action="show" />',
            '<f:be.pageInfo />',
            '<f:be.pagePath />',
            '<f:be.tableList tableName="pages" />',
            '<f:link.file file="{text}">x</f:link.file>',
            '<f:render.text record="{rows.page}" field="title" />',
            '<f:debug.render partial="Card" />',
            '<be:thumbnail image="{text}" />',
            '<be:typoScript.fineDiff from="a" to="b" />',
            '<be:loginLogo />',
        ], ['unsupported' => true]);
    }

    /**
     * The templates of the data providers of the upstream ViewHelper tests, rendered in the
     * oracle's contexts (with the oracle's variables, not those of the upstream tests).
     */
    private function minedCases(): \Generator
    {
        $classes = [];
        foreach (['fluid' => 'Fluid', 'core' => 'Core', 'backend' => 'Backend'] as $extension => $namespace) {
            $directory = ORIGINAL_ROOT . 'typo3/sysext/' . $extension . '/Tests/Functional/ViewHelpers';
            $files = new \RecursiveIteratorIterator(new \RecursiveDirectoryIterator($directory, \FilesystemIterator::SKIP_DOTS));
            foreach ($files as $file) {
                if (!str_ends_with($file->getFilename(), 'Test.php')) {
                    continue;
                }
                $relative = substr($file->getPathname(), strlen($directory) + 1, -4);
                $classes[] = 'TYPO3\\CMS\\' . $namespace . '\\Tests\\Functional\\ViewHelpers\\' . str_replace('/', '\\', $relative);
            }
        }
        sort($classes);
        $all = ['none', 'fe', 'be-admin'];
        $unsupportedTags = [
            'f:image' => $all, 'f:uri.image' => $all, 'f:media' => $all, 'f:sanitize.html' => $all,
            'f:transform.html' => $all, 'f:link.action' => $all, 'f:uri.action' => $all, 'f:render.' => $all,
            'f:form.select ' => $all, 'f:form.select>' => $all, 'f:form.countrySelect' => $all, 'f:debug' => $all,
            'f:link.typolink' => $all, 'f:link.file' => $all, 'f:be.pageInfo' => $all, 'f:be.pagePath' => $all,
            'f:be.tableList' => $all, 'f:form.validationResults' => $all, 'f:form.uploadDeleteCheckbox' => $all,
            'f:cObject' => $all, 'f:format.html' => ['none', 'fe'], 'f:asset.styleAttr' => $all,
            'f:uri.typolink' => ['fe', 'be-admin'], 'be:thumbnail' => $all, 'be:typoScript' => $all,
            'be:loginLogo' => $all, 'be:languageColumn' => $all, 'core:iconForResource' => $all,
            'f:link.email' => ['fe'],
        ];
        $seen = [];
        foreach ($classes as $class) {
            if (!class_exists($class)) {
                continue;
            }
            $reflection = new \ReflectionClass($class);
            foreach ($reflection->getMethods(\ReflectionMethod::IS_STATIC | \ReflectionMethod::IS_PUBLIC) as $method) {
                if (!str_ends_with($method->getName(), 'Provider') && !str_ends_with($method->getName(), 'DataProvider')) {
                    continue;
                }
                try {
                    $data = $method->invoke(null);
                } catch (\Throwable) {
                    continue;
                }
                $templates = [];
                array_walk_recursive($data, static function ($item) use (&$templates): void {
                    if (is_string($item) && preg_match('/[<{](f|core|be):[a-zA-Z]/', $item) && !str_contains($item, 'xmlns:') && !str_contains($item, '{namespace')) {
                        $templates[] = $item;
                    }
                });
                foreach ($templates as $template) {
                    if (isset($seen[$template]) || strlen($template) > 2000) {
                        continue;
                    }
                    $seen[$template] = true;
                    if (str_contains($template, '<be:') || str_contains($template, '{be:')) {
                        $template = '{namespace be=TYPO3\\CMS\\Backend\\ViewHelpers}' . $template;
                    }
                    $unsupported = [];
                    foreach ($unsupportedTags as $tag => $contexts) {
                        if (str_contains($template, '<' . $tag) || str_contains($template, '{' . $tag) || str_contains($template, '-> ' . $tag) || str_contains($template, '->' . $tag)) {
                            $unsupported = array_values(array_unique([...$unsupported, ...$contexts]));
                        }
                    }
                    if (str_contains($template, 'f:format.date') && (str_contains($template, '%') || str_contains($template, 'pattern') || str_contains($template, 'locale'))) {
                        $unsupported = true;
                    }
                    yield [
                        'group' => 'mined ' . substr($class, strrpos($class, '\\') + 1),
                        'contexts' => ['none', 'fe', 'be-admin'],
                        'template' => $template,
                        'unsupported' => $unsupported,
                    ];
                }
            }
        }
    }

    private function write(string $file, array $result, array $listSections): void
    {
        $flags = JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR | JSON_PRESERVE_ZERO_FRACTION | JSON_INVALID_UTF8_SUBSTITUTE;
        $sections = [];
        foreach ($result as $name => $section) {
            if (!in_array($name, $listSections, true)) {
                $sections[] = json_encode($name, $flags) . ': ' . json_encode($section, $flags);
                continue;
            }
            $entries = array_map(static fn($entry) => json_encode($entry, $flags), $section);
            $sections[] = json_encode($name, $flags) . ": [\n" . implode(",\n", $entries) . "\n]";
        }
        $json = str_replace(
            [Environment::getProjectPath(), rtrim(ORIGINAL_ROOT, '/')],
            ['/instance', '/repository'],
            "{\n" . implode(",\n", $sections) . "\n}\n"
        );
        file_put_contents(__DIR__ . '/../tests/fixtures/' . $file, $json);
    }

    /**
     * Values as JSON: lists stay lists, other arrays become objects with their keys in order,
     * objects describe themselves.
     */
    private static function encode(mixed $value): mixed
    {
        if ($value instanceof \DateTimeInterface) {
            return ['__class' => get_class($value), 'timestamp' => $value->getTimestamp(), 'timezone' => $value->getTimezone()->getName()];
        }
        if (is_object($value)) {
            return ['__class' => get_class($value), 'string' => method_exists($value, '__toString') ? (string)$value : null];
        }
        if (is_float($value)) {
            return ['__float' => $value];
        }
        if (is_array($value)) {
            if ($value === []) {
                return ['__array' => []];
            }
            if (array_is_list($value)) {
                return array_map(self::encode(...), $value);
            }
            $pairs = [];
            foreach ($value as $key => $item) {
                $pairs[] = [$key, self::encode($item)];
            }
            return ['__pairs' => $pairs];
        }
        return $value;
    }
}
