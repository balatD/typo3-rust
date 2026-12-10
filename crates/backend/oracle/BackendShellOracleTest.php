<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

use PHPUnit\Framework\Attributes\DataProvider;
use PHPUnit\Framework\Attributes\Test;
use TYPO3\CMS\Backend\Module\ModuleInterface;
use TYPO3\CMS\Backend\Routing\Router;
use TYPO3\CMS\Core\Cache\CacheManager;
use TYPO3\CMS\Core\Controller\ErrorPageController;
use TYPO3\CMS\Core\Core\Bootstrap;
use TYPO3\CMS\Core\Core\ClassLoadingInformation;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Core\RequestId;
use TYPO3\CMS\Core\Crypto\PasswordHashing\PasswordHashFactory;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Error\Http\StatusException;
use TYPO3\CMS\Core\Http\Application;
use TYPO3\CMS\Core\Http\MiddlewareStackResolver;
use TYPO3\CMS\Core\Http\ServerRequest;
use TYPO3\CMS\Core\Imaging\IconRegistry;
use TYPO3\CMS\Core\Package\Cache\PackageDependentCacheIdentifier;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\Core\Page\ImportMapFactory;
use TYPO3\CMS\Core\Tests\Functional\SiteHandling\SiteBasedTestTrait;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\TestingFramework\Core\Functional\Framework\FrameworkState;
use TYPO3\TestingFramework\Core\Functional\Framework\Frontend\InternalRequestContext;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

/**
 * Records requests of logged-in backend users through TYPO3's `Core\Http\Application`: the
 * backend shell (`/typo3/main`), the AJAX endpoints it calls (page tree, context menu, icons,
 * user settings, toolbar), module frames and frontend pages requested with the backend session
 * cookie, with the database changes they cause.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/BackendShellOracleTest.php
 */
final class BackendShellOracleTest extends FunctionalTestCase
{
    use SiteBasedTestTrait;

    protected const LANGUAGE_PRESETS = [
        'EN' => ['id' => 0, 'title' => 'English', 'locale' => 'en_US.UTF-8'],
        'DE' => ['id' => 1, 'title' => 'Deutsch', 'locale' => 'de_DE.UTF-8'],
    ];

    protected array $coreExtensionsToLoad = ['fluid_styled_content', 'filelist', 'info', 'belog', 'beuser', 'tstemplate', 'viewpage'];

    protected array $configurationToUseInTestInstance = [
        'SYS' => [
            'sitename' => 'Rust & "Shell"',
        ],
    ];

    private const PASSWORD = 'password';

    private const TYPOSCRIPT = <<<'TYPOSCRIPT'
page = PAGE
page.10 = COA
page.10.10 = TEXT
page.10.10.field = title
page.10.10.htmlSpecialChars = 1
page.10.10.wrap = <h1>|</h1>
page.10.20 = TEXT
page.10.20.data = context:backend.user:username
page.10.20.htmlSpecialChars = 1
page.10.20.wrap = <p>Backend user: |</p>
TYPOSCRIPT;

    private static array $environment = [];
    private static string $languageDomainCacheBust = '';
    private static array $scenarios = [];

    public static function scenarios(): \Generator
    {
        $https = 'https://localhost';
        $login = static fn(string $username): array => ['POST', $https . '/typo3/login?loginProvider=1433416747', ['body' => [
            'login_status' => 'login',
            'username' => $username,
            'p_field' => '',
            'userident' => self::PASSWORD,
            'loginRefresh' => '',
            '__RequestToken' => '{requestToken}',
            'commandLI' => '',
        ]]];
        $loginPage = ['GET', $https . '/typo3/login', ['compare' => false]];
        $main = ['GET', $https . '/typo3/main?token={token:/typo3/main}', ['headers' => ['Referer' => $https . '/typo3/login']]];
        $ajax = static fn(string $path, string $query = '', string $method = 'GET', array $body = []): array => [
            $method,
            $https . '/typo3/ajax' . $path . '?token={token:/typo3/ajax' . $path . '}' . ($query !== '' ? '&' . $query : ''),
            $body !== [] ? ['body' => $body] : [],
        ];
        $module = static fn(string $path, string $query = ''): array => [
            'GET',
            $https . '/typo3/module' . $path . '?token={token:/typo3/module' . $path . '}' . ($query !== '' ? '&' . $query : ''),
            ['headers' => ['Referer' => $https . '/typo3/main']],
        ];
        $icon = static fn(array $icon): array => [
            'GET',
            $https . '/typo3/ajax/icons?token={token:/typo3/ajax/icons}&icon=' . rawurlencode(json_encode($icon)),
        ];
        $session = static fn(string $username): array => [
            $loginPage,
            $login($username),
            $main,
            $ajax('/page/tree/fetchConfiguration'),
            $ajax('/page/tree/fetchData'),
            $ajax('/page/tree/fetchData', 'parent=3&mount=1&depth=2'),
            $ajax('/page/tree/fetchData', 'parent=5&mount=1&depth=3'),
            $ajax('/page/tree/filterData', 'q=product'),
            $ajax('/page/tree/filterData', 'q=4'),
            $ajax('/page/tree/filterData', 'q='),
            $ajax('/page/tree/fetchRootline', 'identifier=6'),
            $ajax('/page/tree/fetchRootline', 'identifier=0'),
            $ajax('/page/tree/fetchRootline', 'identifier=999'),
            $ajax('/context-menu', 'table=pages&uid=3&context=tree'),
            $ajax('/context-menu', 'table=pages&uid=0&context=tree'),
            $icon(['apps-pagetree-page-default', 'small', null, 'default', 'inline']),
            $icon(['apps-pagetree-folder-default', 'medium', 'overlay-hidden', 'disabled', '']),
            $ajax('/usersettings/process', 'action=getAll'),
            $ajax('/usersettings/process', '', 'POST', ['action' => 'set', 'key' => 'BackendComponents.States.Pagetree', 'value' => ['stateHash' => ['0_1' => '1', '1_3' => '1']]]),
            $ajax('/usersettings/process', '', 'POST', ['action' => 'set', 'key' => 'modulemenu', 'value' => '{"site":true}']),
            $ajax('/usersettings/process', '', 'POST', ['action' => 'set', 'key' => 'recentPages', 'value' => '1']),
            $ajax('/usersettings/process', '', 'POST', ['action' => 'addToList', 'key' => 'recentPages', 'value' => '3']),
            $ajax('/usersettings/process', '', 'POST', ['action' => 'removeFromList', 'key' => 'recentPages', 'value' => '1']),
            $ajax('/usersettings/process', '', 'POST', ['action' => 'unset', 'key' => 'recentPages']),
            $ajax('/system-information/render'),
            $ajax('/module-menu'),
            $ajax('/topbar'),
            $ajax('/bookmark/list'),
            $ajax('/livesearch/form'),
            ['GET', $https . '/typo3/language/domain/en/{languageDomainCacheBust}/core.bookmarks'],
            ['GET', $https . '/typo3/language/domain/en/{languageDomainCacheBust}/backend.messages'],
            ['GET', $https . '/typo3/language/domain/en/{languageDomainCacheBust}/no-domain'],
            $ajax('/filestorage/tree/fetchData'),
            $ajax('/cache/page/flush', '', 'POST', ['id' => '3']),
            $ajax('/cache/page/flush', '', 'POST', ['id' => '9']),
            $module('/web/layout'),
            ['GET', $https . '/typo3/module/web/layout?token={token:/typo3/module/web/layout}', ['headers' => ['Sec-Fetch-Dest' => 'document']]],
            $ajax('/page/tree/setTemporaryMountPoint', '', 'POST', ['pid' => '3']),
            $ajax('/page/tree/fetchConfiguration'),
            $ajax('/page/tree/fetchData'),
            ['GET', $https . '/typo3/main?token={token:/typo3/main}', ['headers' => ['Referer' => $https . '/typo3/main']]],
            ['GET', $https . '/'],
            ['GET', $https . '/about-us'],
            ['GET', $https . '/de/'],
            ['GET', $https . '/favicon.ico'],
            ['GET', $https . '/hidden-page'],
            // The content of the page and list modules is not ported yet: their responses come last.
            $module('/web/layout', 'id=1'),
            $module('/content/records', 'id=3'),
        ];
        $adminOnly = [
            $ajax('/cache/group/pages/flush', '', 'POST', []),
            $ajax('/cache/group/all/flush', '', 'POST', []),
        ];

        yield 'admin' => [array_merge(array_slice($session('admin'), 0, 3), $adminOnly, array_slice($session('admin'), 3))];
        yield 'editor' => [$session('editor')];
        yield 'admin with user TSconfig' => [[
            $loginPage,
            $login('admin'),
            $main,
            $ajax('/page/tree/fetchConfiguration'),
            $ajax('/page/tree/fetchData'),
        ], ['admin' => "options.pageTree.showPageIdWithTitle = 1\noptions.pageTree.showNavTitle = 1\noptions.hideModules = page_preview,about\noptions.enableBookmarks = 0\noptions.clearCache.all = 0\noptions.pageTree.label.3.label = Shop\noptions.hideRecords.pages = 8"]];
        yield 'editor with start module' => [[
            $loginPage,
            $login('editor'),
            $main,
            $ajax('/usersettings/process', '', 'POST', ['action' => 'set', 'key' => 'startModule', 'value' => 'records']),
            ['GET', $https . '/typo3/main?token={token:/typo3/main}', ['headers' => ['Referer' => $https . '/typo3/main']]],
        ]];
        yield 'main with redirect to a module' => [[
            $loginPage,
            $login('admin'),
            ['GET', $https . '/typo3/main?token={token:/typo3/main}&redirect=records&redirectParams=' . rawurlencode('id=3'), ['headers' => ['Referer' => $https . '/typo3/main']]],
        ]];
    }

    protected function setUp(): void
    {
        parent::setUp();
        $this->importCSVDataSet(__DIR__ . '/ShellFixtures/shell.csv');
        $this->writeSiteConfiguration(
            'shell',
            $this->buildSiteConfiguration(1, '/'),
            [
                $this->buildDefaultLanguageConfiguration('EN', '/'),
                $this->buildLanguageConfiguration('DE', '/de/', ['EN']),
            ],
        );
        $this->setUpFrontendRootPage(1, [], ['title' => 'Shell']);
        $this->get(ConnectionPool::class)->getConnectionForTable('sys_template')
            ->update('sys_template', ['config' => self::TYPOSCRIPT], ['pid' => 1]);
    }

    #[DataProvider('scenarios')]
    #[Test]
    public function record(array $steps, array $tsConfig = []): void
    {
        self::$languageDomainCacheBust = $this->get(PackageDependentCacheIdentifier::class)
            ->withAdditionalHashedIdentifier('JavaScriptLanguageDomain')->toString();
        $this->get(CacheManager::class)->getCache('ratelimiter')->flush();
        $hash = GeneralUtility::makeInstance(PasswordHashFactory::class)->getDefaultHashInstance('BE')->getHashedPassword(self::PASSWORD);
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('be_users');
        $connection->update('be_users', ['password' => $hash], ['deleted' => 0]);
        foreach ($tsConfig as $username => $typoScript) {
            $connection->update('be_users', ['TSconfig' => $typoScript], ['username' => $username]);
        }

        $database = $this->databaseContents();
        $jar = [];
        $recorded = [];
        $bodies = [];
        foreach ($steps as $step) {
            [$method, $url] = $step;
            $options = $step[2] ?? [];
            $template = [
                'url' => $url,
                'body' => $options['body'] ?? null,
            ];
            $body = $this->resolvePlaceholders($options['body'] ?? null, $bodies);
            $url = $this->resolvePlaceholders($url, $bodies);
            $request = [
                'method' => $method,
                'url' => $url,
                'headers' => $options['headers'] ?? [],
                'server' => [],
                'cookies' => $jar,
                'body' => $body,
                'template' => $template,
                'compare' => $options['compare'] ?? true,
            ];
            $response = $this->executeRequest($request);
            $jar = $this->updateJar($jar, $response['headers']['Set-Cookie'] ?? []);
            $bodies[] = $response['body'] . "\n" . implode("\n", $response['headers']['location'] ?? []);
            $recorded[] = [
                'request' => $request,
                'response' => $response,
                'database' => $this->observedTables(),
            ];
        }

        self::$scenarios[$this->dataName()] = [
            'tsConfig' => $tsConfig,
            'database' => $database,
            'steps' => $recorded,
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
        file_put_contents(__DIR__ . '/../tests/fixtures/backend-shell.json', $json . "\n");
    }

    /**
     * Runs one request through the entry point of `index.php` with a fresh container.
     */
    private function executeRequest(array $request): array
    {
        $uri = new \TYPO3\CMS\Core\Http\Uri($request['url']);
        $query = [];
        parse_str($uri->getQuery(), $query);
        $server = self::serverParams($request);
        FrameworkState::push();
        FrameworkState::reset();
        unset($GLOBALS['LANG'], $GLOBALS['BE_USER']);
        $GLOBALS['_SERVER'] = $server + $GLOBALS['_SERVER'];
        try {
            $container = Bootstrap::init(ClassLoadingInformation::getClassLoader());
            $time = time();
            $GLOBALS['EXEC_TIME'] = $time;
            $GLOBALS['SIM_EXEC_TIME'] = $time;
            $GLOBALS['ACCESS_TIME'] = $time - $time % 60;
            $GLOBALS['SIM_ACCESS_TIME'] = $GLOBALS['ACCESS_TIME'];
            $requestId = $container->get(RequestId::class);
            $globals = [
                'execTime' => $time,
                'requestId' => [
                    'long' => $requestId->long,
                    'short' => $requestId->short,
                    'microtime' => $requestId->microtime,
                    'nonce' => $requestId->nonce->value,
                ],
            ];
            $serverRequest = (new ServerRequest($uri, $request['method'], 'php://input', $request['headers'], $server))
                ->withCookieParams($request['cookies'])
                ->withQueryParams($query)
                ->withAttribute('typo3.testing.context', new InternalRequestContext());
            if ($request['body'] !== null) {
                $serverRequest = $serverRequest->withParsedBody($request['body']);
            }
            try {
                $response = $container->get(Application::class)->handle($serverRequest);
            } catch (StatusException $exception) {
                $response = $this->productionExceptionHandlerOutput($exception);
            } catch (\Throwable $exception) {
                $response = [
                    'status' => 500,
                    'headers' => [],
                    'body' => '',
                    'exception' => ['class' => get_class($exception), 'code' => $exception->getCode(), 'message' => $exception->getMessage()],
                ];
            }
            $globals['timeAfter'] = time();
        } finally {
            while (ob_get_level() > 1) {
                ob_end_clean();
            }
            FrameworkState::pop();
        }
        if (is_array($response)) {
            return $response + ['globals' => $globals];
        }
        return [
            'status' => $response->getStatusCode(),
            'headers' => $response->getHeaders(),
            'body' => (string)$response->getBody(),
            'globals' => $globals,
        ];
    }

    /**
     * The server parameters a web server sets for the request (`$_SERVER`).
     */
    private static function serverParams(array $request): array
    {
        $uri = new \TYPO3\CMS\Core\Http\Uri($request['url']);
        $https = $uri->getScheme() === 'https';
        $host = $uri->getHost() . ($uri->getPort() !== null ? ':' . $uri->getPort() : '');
        $server = [
            'DOCUMENT_ROOT' => Environment::getPublicPath(),
            'HTTP_HOST' => $host,
            'SERVER_NAME' => $uri->getHost(),
            'SERVER_PORT' => (string)($uri->getPort() ?? ($https ? 443 : 80)),
            'SERVER_ADDR' => '127.0.0.1',
            'REMOTE_ADDR' => '127.0.0.1',
            'SCRIPT_NAME' => '/index.php',
            'SCRIPT_FILENAME' => Environment::getPublicPath() . '/index.php',
            'PHP_SELF' => '/index.php',
            'QUERY_STRING' => $uri->getQuery(),
            'REQUEST_URI' => $uri->getPath() . ($uri->getQuery() !== '' ? '?' . $uri->getQuery() : ''),
            'REQUEST_METHOD' => $request['method'],
            'HTTPS' => $https ? 'on' : 'off',
        ];
        foreach ($request['headers'] as $name => $value) {
            $server['HTTP_' . strtoupper(str_replace('-', '_', $name))] = $value;
        }
        return $request['server'] + $server;
    }

    private function productionExceptionHandlerOutput(StatusException $exception): array
    {
        $status = 500;
        foreach ($exception->getStatusHeaders() as $header) {
            if (preg_match('/^HTTP\/[\d.]+\s+(\d{3})/', $header, $matches)) {
                $status = (int)$matches[1];
                break;
            }
        }
        return [
            'status' => $status,
            'headers' => ['Content-Type' => ['text/html; charset=UTF-8']],
            'body' => GeneralUtility::makeInstance(ErrorPageController::class)->errorAction(
                $exception->getTitle(),
                $exception->getMessage(),
                $exception->getCode(),
                $status
            ),
            'exception' => ['class' => get_class($exception), 'code' => $exception->getCode()],
        ];
    }

    /**
     * `{requestToken}` is the request token of the latest login form, `{token:<path>}` the route
     * token of the latest link to that path, also in JSON with escaped slashes.
     */
    private function resolvePlaceholders(mixed $value, array $bodies): mixed
    {
        if (is_array($value)) {
            return array_map(fn(mixed $item): mixed => $this->resolvePlaceholders($item, $bodies), $value);
        }
        if (!is_string($value)) {
            return $value;
        }
        $value = str_replace('{languageDomainCacheBust}', self::$languageDomainCacheBust, $value);
        return preg_replace_callback('/\\{(requestToken|token:[^}]+)\\}/', static function (array $placeholder) use ($bodies): string {
            $pattern = $placeholder[1] === 'requestToken'
                ? '/(?:name="__RequestToken" value="|"requestToken":")([^"]*)"/'
                : '#' . str_replace('/', '\\\\?/', preg_quote(substr($placeholder[1], 6), '#')) . '\\?token=([0-9a-f]+)#';
            foreach (array_reverse($bodies) as $body) {
                if (preg_match($pattern, $body, $matches)) {
                    return $matches[1];
                }
            }
            return '';
        }, $value);
    }

    private function updateJar(array $jar, array $setCookies): array
    {
        foreach ($setCookies as $setCookie) {
            $parts = explode(';', $setCookie);
            [$name, $value] = explode('=', array_shift($parts), 2) + [1 => ''];
            $expired = $value === 'deleted';
            foreach ($parts as $part) {
                if (strcasecmp(trim($part), 'Max-Age=0') === 0) {
                    $expired = true;
                }
            }
            if ($expired) {
                unset($jar[$name]);
            } else {
                $jar[$name] = urldecode($value);
            }
        }
        return $jar;
    }

    private function observedTables(): array
    {
        $connection = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
        $tables = [];
        foreach (['be_sessions' => 'ses_id', 'sys_log' => 'uid', 'be_users' => 'uid', 'sys_registry' => 'uid'] as $table => $order) {
            $queryBuilder = $connection->createQueryBuilder();
            $queryBuilder->getRestrictions()->removeAll();
            $columns = $table === 'be_users' ? ['uid', 'username', 'lastlogin', 'uc', 'user_settings'] : ['*'];
            $tables[$table] = $queryBuilder->select(...$columns)->from($table)->orderBy($order)->executeQuery()->fetchAllAssociative();
        }
        return $tables;
    }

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

    /**
     * The merged `Configuration/Backend/Modules.php` of the active packages, as the
     * `backend.modules` service collects them.
     */
    public static function moduleConfigurations(PackageManager $packageManager): array
    {
        $modules = [];
        foreach ($packageManager->getActivePackages() as $package) {
            $file = $package->getPackagePath() . 'Configuration/Backend/Modules.php';
            if (!is_file($file)) {
                continue;
            }
            $definitions = require $file;
            if (!is_array($definitions)) {
                continue;
            }
            foreach ($definitions as &$definition) {
                $definition['packageName'] = $package->getValueFromComposerManifest('name');
                $definition['absolutePackagePath'] = $package->getPackagePath();
            }
            unset($definition);
            $modules = array_merge($modules, $definitions);
        }
        return json_decode(json_encode($modules, JSON_PARTIAL_OUTPUT_ON_ERROR), true);
    }

    /**
     * What the system information toolbar item reads of PHP and the database.
     */
    public static function systemInformation(): array
    {
        $debuggers = [];
        foreach (['xdebug', 'Zend Debugger'] as $debugger) {
            if (extension_loaded($debugger)) {
                $debuggers[] = sprintf('%s %s', $debugger, phpversion($debugger) ?: '');
            }
        }
        $databases = [];
        $connectionPool = GeneralUtility::makeInstance(ConnectionPool::class);
        foreach ($connectionPool->getConnectionNames() as $connectionName) {
            $databases[$connectionName] = $connectionPool->getConnectionByName($connectionName)->getPlatformServerVersion();
        }
        return [
            'phpVersion' => PHP_VERSION,
            'operatingSystem' => PHP_OS . ' ' . php_uname('r'),
            'operatingSystemFamily' => PHP_OS_FAMILY,
            'webServer' => $_SERVER['SERVER_SOFTWARE'] ?? '',
            'debuggers' => $debuggers,
            'databases' => $databases,
            'composerMode' => Environment::isComposerMode(),
            'timezone' => date_default_timezone_get(),
        ];
    }

    private function environment(): array
    {
        $packages = [];
        foreach ($this->get(PackageManager::class)->getActivePackages() as $package) {
            $javaScriptModules = $package->getPackagePath() . 'Configuration/JavaScriptModules.php';
            $packages[] = [
                'key' => $package->getPackageKey(),
                'composerName' => $package->getValueFromComposerManifest('name'),
                'version' => $package->getPackageMetaData()->getVersion(),
                'path' => $package->getPackagePath(),
                'realPath' => realpath($package->getPackagePath()) . '/',
                'javaScriptModules' => is_file($javaScriptModules) ? require $javaScriptModules : null,
            ];
        }
        $connection = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
        $schema = $connection
            ->executeQuery("SELECT sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'cache_%' AND name NOT LIKE 'sqlite_%'")
            ->fetchFirstColumn();
        $routes = [];
        foreach ($this->get(Router::class)->getRoutes() as $identifier => $route) {
            $options = $route->getOptions();
            unset($options['compiler_class'], $options['utf8'], $options['absolutePackagePath']);
            if (($options['module'] ?? null) instanceof ModuleInterface) {
                $options['module'] = $options['module']->getIdentifier();
            }
            $routes[$identifier] = [
                'path' => $route->getPath(),
                'methods' => $route->getMethods(),
                'options' => json_decode(json_encode($options, JSON_PARTIAL_OUTPUT_ON_ERROR), true),
            ];
        }
        $resolver = $this->get(MiddlewareStackResolver::class);
        $importMap = $this->get(ImportMapFactory::class)->create();
        $importMaps = (new \ReflectionMethod($importMap, 'getImportMaps'))->invoke($importMap);
        $cacheIdentifier = $this->get(PackageDependentCacheIdentifier::class);
        return [
            'projectPath' => Environment::getProjectPath(),
            'publicPath' => Environment::getPublicPath(),
            'labelsPath' => Environment::getLabelsPath(),
            'context' => (string)Environment::getContext(),
            'packages' => $packages,
            'schema' => $schema,
            'middlewares' => [
                'core' => array_keys($resolver->resolve('core')->getArrayCopy()),
                'backend' => array_keys($resolver->resolve('backend')->getArrayCopy()),
                'frontend' => array_keys($resolver->resolve('frontend')->getArrayCopy()),
            ],
            'routes' => $routes,
            'modules' => self::moduleConfigurations($this->get(PackageManager::class)),
            'systemInformation' => self::systemInformation(),
            'sites' => ['shell' => file_get_contents($this->instancePath . '/typo3conf/sites/shell/config.yaml')],
            'backendIconsCacheIdentifier' => $this->get(IconRegistry::class)->getBackendIconsCacheIdentifier(),
            'javaScriptLanguageDomainCacheIdentifier' => $cacheIdentifier->withAdditionalHashedIdentifier('JavaScriptLanguageDomain')->toString(),
            'importMaps' => $importMaps,
            'tca' => $GLOBALS['TCA'],
            'confVars' => [
                'FE' => $GLOBALS['TYPO3_CONF_VARS']['FE'],
                'BE' => $GLOBALS['TYPO3_CONF_VARS']['BE'],
                'SYS' => $GLOBALS['TYPO3_CONF_VARS']['SYS'],
                'EXTENSIONS' => $GLOBALS['TYPO3_CONF_VARS']['EXTENSIONS'] ?? [],
                'EXTCONF' => ['backend' => $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['backend'] ?? []],
                'LANG' => $GLOBALS['TYPO3_CONF_VARS']['LANG'] ?? [],
            ],
        ];
    }
}
