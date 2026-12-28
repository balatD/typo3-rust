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
use TYPO3\CMS\Core\Http\StreamFactory;
use TYPO3\CMS\Core\Imaging\IconRegistry;
use TYPO3\CMS\Core\Package\Cache\PackageDependentCacheIdentifier;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\Core\Page\ImportMapFactory;
use TYPO3\CMS\Core\Tests\Functional\SiteHandling\SiteBasedTestTrait;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\TestingFramework\Core\Functional\Framework\FrameworkState;
use TYPO3\TestingFramework\Core\Functional\Framework\Frontend\InternalRequestContext;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

require_once __DIR__ . '/../../schema/oracle/StoredSchema.php';
require_once __DIR__ . '/../../schema/oracle/SqlOfTheSystem.php';
require_once __DIR__ . '/../../schema/oracle/DataSetsOfTheSystem.php';

/**
 * Records the content of the Page module (`web_layout`) and the List module (`records`), the
 * context menu of records and the AJAX endpoints these modules call, for an administrator and an
 * editor (restricted columns, languages and content types), with page TSconfig variants, through
 * TYPO3's `Core\Http\Application`, together with the database changes they cause.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/BackendModulesOracleTest.php
 */
class BackendModulesOracleTest extends FunctionalTestCase
{
    use \TYPO3\CMS\RustOracle\Schema\DataSetsOfTheSystem;

    use SiteBasedTestTrait;

    protected const LANGUAGE_PRESETS = [
        'EN' => ['id' => 0, 'title' => 'English', 'locale' => 'en_US.UTF-8'],
        'DE' => ['id' => 1, 'title' => 'Deutsch', 'locale' => 'de_DE.UTF-8'],
        'FR' => ['id' => 2, 'title' => 'Français', 'locale' => 'fr_FR.UTF-8'],
    ];

    protected array $coreExtensionsToLoad = ['fluid_styled_content', 'filelist', 'info', 'setup', 'belog', 'beuser', 'tstemplate', 'viewpage'];

    protected array $configurationToUseInTestInstance = [
        'SYS' => [
            'sitename' => 'Rust Modules',
        ],
    ];

    protected const FIXTURE = 'backend-modules.json';

    protected const PASSWORD = 'password';

    /**
     * Files of the instance the scenarios read (relative to the public path).
     */
    private const FILES = [
        'fileadmin/preview/Text.fluid.html' => "<div class=\"custom-preview\">\n    <strong>{record.header}</strong> (uid {record.uid}, colPos {record.colPos})\n    <f:format.raw>{record.bodytext}</f:format.raw>\n</div>\n",
    ];

    private static array $environment = [];
    private static string $languageDomainCacheBust = '';
    private static array $scenarios = [];

    private int $started = 0;

    /** The time of the request that runs or is prepared. */
    protected int $requestTime = 0;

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
        $main = ['GET', $https . '/typo3/main?token={token:/typo3/main}', ['headers' => ['Referer' => $https . '/typo3/login'], 'compare' => false]];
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
        $layout = static fn(string $query): array => $module('/web/layout', $query);
        $records = static fn(string $query): array => $module('/content/records', $query);
        $contextMenu = static fn(string $query): array => $ajax('/context-menu', $query);
        $start = static fn(string $username): array => [$loginPage, $login($username), $main];

        $pageModule = [
            $layout('id=1'),
            $layout('id=2'),
            $layout('id=14'),
            $layout('id=3'),
            $layout('id=4'),
            $layout('id=4&languages%5B0%5D=1'),
            $layout('id=4&viewMode=2&languages%5B0%5D=0&languages%5B1%5D=1&languages%5B2%5D=2'),
            $layout('id=4'),
            $layout('id=4&viewMode=1&languages%5B0%5D=0'),
            $layout('id=1&viewMode=2&languages%5B0%5D=0&languages%5B1%5D=1'),
            $layout('id=5'),
            $layout('id=5&showHidden=0'),
            $layout('id=5&showHidden=1'),
            $layout('id=6'),
            $layout('id=7'),
            $layout('id=8'),
            $layout('id=9'),
            $layout('id=12'),
            $layout('id=13'),
        ];
        $contextMenus = [
            $contextMenu('table=tt_content&uid=1'),
            $contextMenu('table=tt_content&uid=7'),
            $contextMenu('table=tt_content&uid=43'),
            $contextMenu('table=tt_content&uid=50'),
            $contextMenu('table=tt_content&uid=90'),
            $contextMenu('table=sys_category&uid=1'),
            $contextMenu('table=sys_category&uid=7'),
            $contextMenu('table=backend_layout&uid=1'),
            $contextMenu('table=pages&uid=4'),
            $contextMenu('table=tt_content&uid=999'),
        ];
        $listModule = [
            $records('id=6'),
            $records('id=6&table=sys_category'),
            $records('id=6&table=sys_category&pointer=10'),
            $records('id=6&table=sys_category&pointer=20'),
            $records('id=6&table=sys_category&sortField=title&sortRev=1'),
            $records('id=6&searchTerm=Category%200&search_levels=0'),
            $records('id=6&searchTerm=Deep&search_levels=1'),
            $records('id=4'),
            $records('id=1'),
            $records('id=5'),
            $ajax('/show/columns/selector', 'id=6&table=sys_category'),
            $ajax('/show/columns', '', 'POST', ['table' => 'sys_category', 'selectedColumns' => ['title', 'description', 'parent', 'hidden']]),
            $records('id=6&table=sys_category'),
            ['POST', $https . '/typo3/clipboard/process?token={token:/typo3/clipboard/process}&action=getClipboardData', ['body' => ['table' => '']]],
        ];

        yield 'admin' => [array_merge($start('admin'), $pageModule, $contextMenus, $listModule, [$records('id=0'), $records('id=0&table=pages')])];
        yield 'editor' => [array_merge($start('editor'), $pageModule, $contextMenus, $listModule)];
        yield 'admin with page TSconfig overrides' => [array_merge($start('admin'), [
            $layout('id=1'),
            $layout('id=2'),
            $layout('id=3'),
            $layout('id=4'),
            $layout('id=4&viewMode=2&languages%5B0%5D=0&languages%5B1%5D=1'),
            $layout('id=5'),
            $contextMenu('table=tt_content&uid=1'),
            $records('id=6'),
            $records('id=1'),
            $records('id=4'),
        ]), ['admin' => implode("\n", [
            'page.mod.web_layout.hideRestrictedCols = 1',
            'page.mod.SHARED.colPos_list = 0,1',
            'page.mod.web_layout.allowInconsistentLanguageHandling = 1',
            'page.mod.web_layout.tt_content.preview.header = fileadmin/preview/Text.fluid.html',
            'page.mod.web_list.hideTables = backend_layout',
            'page.mod.web_list.hideTranslations = sys_category',
            'page.mod.web_list.enableClipBoard = deactivated',
            'page.mod.web_list.disableSearchBox = 1',
            'page.mod.web_list.table.tt_content.hideTable = 0',
            'options.contextMenu.table.tt_content.disableItems = edit,delete',
            'options.disableDelete.tt_content = 1',
        ])]];
        yield 'editor without translations' => [array_merge($start('editor'), [
            $layout('id=4&viewMode=2&languages%5B0%5D=0&languages%5B1%5D=1&languages%5B2%5D=2'),
            $layout('id=5'),
            $records('id=4'),
            $records('id=5'),
        ]), ['editor' => implode("\n", [
            'page.mod.web_layout.menu.functions.2 = 0',
            'page.mod.web_list.searchLevel.default = 1',
            'page.mod.web_list.clickTitleMode = info',
        ])]];
    }

    protected function setUp(): void
    {
        parent::setUp();
        $this->importCSVDataSet(__DIR__ . '/ModulesFixtures/modules.csv');
        $this->writeSiteConfiguration(
            'modules',
            $this->buildSiteConfiguration(1, '/'),
            [
                $this->buildDefaultLanguageConfiguration('EN', '/'),
                $this->buildLanguageConfiguration('DE', '/de/', ['EN']),
                $this->buildLanguageConfiguration('FR', '/fr/', ['EN']),
            ],
        );
        $this->setUpFrontendRootPage(1, [], ['title' => 'Modules']);
        foreach (self::FILES as $file => $content) {
            GeneralUtility::mkdir_deep(dirname($this->instancePath . '/' . $file));
            file_put_contents($this->instancePath . '/' . $file, $content);
        }
    }

    /**
     * Update signals are only stored for web requests.
     */
    protected static function switchCli(bool $cli): void
    {
        Environment::initialize(
            Environment::getContext(),
            $cli,
            Environment::isComposerMode(),
            Environment::getProjectPath(),
            Environment::getPublicPath(),
            Environment::getVarPath(),
            Environment::getConfigPath(),
            Environment::getCurrentScript(),
            Environment::isWindows() ? 'WINDOWS' : 'UNIX',
        );
    }

    #[DataProvider('scenarios')]
    #[Test]
    public function record(array $steps, array $tsConfig = [], array $configuration = []): void
    {
        if ($configuration !== []) {
            file_put_contents(
                $this->additionalConfigurationFile(),
                "<?php\n\$GLOBALS['TYPO3_CONF_VARS'] = array_replace_recursive(\$GLOBALS['TYPO3_CONF_VARS'], " . var_export($configuration, true) . ");\n"
            );
        }
        self::$languageDomainCacheBust = $this->get(PackageDependentCacheIdentifier::class)
            ->withAdditionalHashedIdentifier('JavaScriptLanguageDomain')->toString();
        $this->get(CacheManager::class)->getCache('ratelimiter')->flush();
        $hash = GeneralUtility::makeInstance(PasswordHashFactory::class)->getDefaultHashInstance('BE')->getHashedPassword(self::PASSWORD);
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('be_users');
        $connection->update('be_users', ['password' => $hash], ['deleted' => 0]);
        foreach ($tsConfig as $username => $typoScript) {
            $connection->update('be_users', ['TSconfig' => $typoScript], ['username' => $username]);
        }

        // A scenario before may have set the zone of its configuration
        date_default_timezone_set('UTC');
        $this->started = time();
        $database = $this->databaseContents();
        $jars = [];
        $recorded = [];
        $bodies = [];
        foreach ($steps as $step) {
            [$method, $url] = $step;
            $options = $step[2] ?? [];
            $template = [
                'url' => $url,
                'body' => $options['body'] ?? null,
            ];
            // Steps of another browser have cookies and pages of their own
            $session = $options['session'] ?? '';
            $jar = $jars[$session] ?? [];
            $links = $bodies[$options['links'] ?? $session] ?? [];
            if (isset($options['sql'])) {
                $options['sql'] = array_map(\TYPO3\CMS\RustOracle\Schema\SqlOfTheSystem::statement(...), $options['sql']);
            }
            foreach ($options['sql'] ?? [] as $statement) {
                $connection->executeStatement($statement);
            }
            // The seconds since the scenario started
            $this->requestTime = $options['at'] ?? (isset($options['time']) ? $this->started + $options['time'] : time());
            $body = $this->resolvePlaceholders($options['body'] ?? null, $links);
            $url = $this->resolvePlaceholders($url, $links);
            $request = [
                'method' => $method,
                'url' => $url,
                'headers' => $options['headers'] ?? [],
                'server' => $options['server'] ?? [],
                'cookies' => $jar,
                'body' => $body,
                'template' => $template,
                'uploadedFiles' => $options['uploadedFiles'] ?? [],
                'compare' => $options['compare'] ?? true,
            ] + array_intersect_key($options, ['session' => 0, 'links' => 0, 'sql' => 0, 'time' => 0, 'ported' => 0, 'rawBody' => 0, 'tokens' => 0]);
            $response = $method === 'COMMAND' ? $this->executeCommand($request) : $this->executeRequest($request);
            $jars[$session] = $this->updateJar($jar, $response['headers']['Set-Cookie'] ?? []);
            $bodies[$session][] = $response['body'] . "\n" . implode("\n", $response['headers']['location'] ?? [])
                . "\n" . implode("\n", $response['headers']['Content-Security-Policy'] ?? $response['headers']['Content-Security-Policy-Report-Only'] ?? []);
            $observed = [];
            if (($mails = $this->receivedMails()) !== '') {
                $bodies[$session][] = quoted_printable_decode($mails);
                $observed['mails'] = $mails;
            }
            $recorded[] = [
                'request' => $request,
                'response' => $request['compare'] ? $response : ['body' => ''] + $response,
                'database' => $this->observedTables(),
            ] + $observed;
        }

        self::$scenarios[$this->dataName()] = [
            'tsConfig' => $tsConfig,
            'database' => $database,
            'steps' => $recorded,
        ] + ($configuration !== [] ? ['configuration' => $configuration] : []);
        self::$environment = $this->environment();
        self::assertTrue(true);
    }

    private function additionalConfigurationFile(): string
    {
        return $this->instancePath . '/typo3conf/system/additional.php';
    }

    protected function tearDown(): void
    {
        @unlink($this->additionalConfigurationFile());
        parent::tearDown();
    }

    /**
     * The mails since the last request as the transport "mbox" writes them.
     */
    protected function receivedMails(): string
    {
        $file = $GLOBALS['TYPO3_CONF_VARS']['MAIL']['transport_mbox_file'] ?? '';
        $mails = $file !== '' && is_file($file) ? file_get_contents($file) : '';
        if ($mails !== '') {
            unlink($file);
        }
        return $mails;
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
        file_put_contents(__DIR__ . '/../tests/fixtures/' . static::FIXTURE, $json . "\n");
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
            $time = $this->requestTime;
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
                ->withUploadedFiles($this->uploadedFiles($request['uploadedFiles']))
                ->withAttribute('typo3.testing.context', new InternalRequestContext());
            if (isset($request['rawBody'])) {
                $serverRequest = $serverRequest->withBody((new StreamFactory())->createStream($request['rawBody']));
            }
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
     * Runs a console command like `bin/typo3` with a fresh container: `tokens` are its name, arguments and
     * options. The body is the standard output, `errors` the other one, `status` the exit code.
     */
    private function executeCommand(array $request): array
    {
        FrameworkState::push();
        FrameworkState::reset();
        unset($GLOBALS['LANG'], $GLOBALS['BE_USER']);
        try {
            $container = Bootstrap::init(ClassLoadingInformation::getClassLoader());
            $time = $this->requestTime;
            $GLOBALS['EXEC_TIME'] = $GLOBALS['SIM_EXEC_TIME'] = $time;
            $GLOBALS['ACCESS_TIME'] = $GLOBALS['SIM_ACCESS_TIME'] = $time - $time % 60;
            $container->get(\TYPO3\CMS\Core\Context\Context::class)->setAspect('date', new \TYPO3\CMS\Core\Context\DateTimeAspect(\TYPO3\CMS\Core\Domain\DateTimeFactory::createFromTimestamp($time)));
            $requestId = $container->get(RequestId::class);
            $globals = ['execTime' => $time, 'timeAfter' => $time, 'requestId' => [
                'long' => $requestId->long, 'short' => $requestId->short, 'microtime' => $requestId->microtime, 'nonce' => $requestId->nonce->value,
            ]];
            $application = new \Symfony\Component\Console\Application('TYPO3 CMS');
            $application->setAutoExit(false);
            $application->setCatchExceptions(false);
            $application->setCommandLoader($container->get(\TYPO3\CMS\Core\Console\CommandRegistry::class));
            Bootstrap::initializeBackendUser(\TYPO3\CMS\Core\Authentication\CommandLineUserAuthentication::class);
            $GLOBALS['LANG'] = $container->get(\TYPO3\CMS\Core\Localization\LanguageServiceFactory::class)->createFromUserPreferences($GLOBALS['BE_USER']);
            $output = new MemoryConsoleOutput();
            $exception = null;
            $status = 0;
            putenv('COLUMNS=80');
            try {
                $status = $application->run(new \Symfony\Component\Console\Input\ArgvInput(['typo3', ...$request['tokens']]), $output);
            } catch (\Throwable $throwable) {
                $exception = ['class' => get_class($throwable), 'code' => $throwable->getCode(), 'message' => $throwable->getMessage()];
            }
            putenv('SHELL_VERBOSITY');
            unset($_ENV['SHELL_VERBOSITY'], $_SERVER['SHELL_VERBOSITY']);
        } finally {
            while (ob_get_level() > 1) {
                ob_end_clean();
            }
            FrameworkState::pop();
        }
        // The port has no PHP file and line to name
        $color = '(?:\e\[[\d;]*m)*';
        $errors = preg_replace('/\n' . $color . ' {80}' . $color . '\n' . $color . ' {9}File:.*?(?=\n' . $color . ' {80}|\n\n)/s', '', $output->fetchErrors());
        return ['status' => $status, 'headers' => [], 'body' => $output->fetch(), 'errors' => $errors, 'globals' => $globals]
            + ($exception !== null ? ['exception' => $exception] : []);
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
     * token of the latest link to that path, also in JSON with escaped slashes, `{url:<path>}`
     * the latest link to that path, `{query:<names>:<path>}` parameters of it, `{json:<path>}` a
     * value of the latest response, also an array, `{reportUri}` the reporting address of the
     * latest policy.
     */
    protected function resolvePlaceholders(mixed $value, array $bodies): mixed
    {
        if (is_array($value)) {
            return array_map(fn(mixed $item): mixed => $this->resolvePlaceholders($item, $bodies), $value);
        }
        if (!is_string($value)) {
            return $value;
        }
        if (preg_match('/^\\{json:([^}]+)\\}$/', $value, $matches)) {
            $json = json_decode(strtok((string)end($bodies), "\n"), true);
            foreach (explode('.', $matches[1]) as $key) {
                $json = $json[$key] ?? null;
            }
            return is_array($json) ? $json : (string)$json;
        }
        $value = preg_replace_callback('/\\{reportUri\\}/', static function () use ($bodies): string {
            foreach (array_reverse($bodies) as $body) {
                if (preg_match('/ report-uri ([^ ;]+)/', $body, $matches)) {
                    return $matches[1];
                }
            }
            return '';
        }, $value);
        $value = str_replace('{languageDomainCacheBust}', self::$languageDomainCacheBust, $value);
        return preg_replace_callback('/\\{(requestToken|token:[^}]+|field:[^}]+|url:[^}]+|query:[^}]+)\\}/', static function (array $placeholder) use ($bodies): string {
            if (str_starts_with($placeholder[1], 'field:')) {
                foreach (array_reverse($bodies) as $body) {
                    if (preg_match('/name="' . preg_quote(substr($placeholder[1], 6), '/') . '" value="([^"]*)"/', $body, $matches)) {
                        return htmlspecialchars_decode($matches[1]);
                    }
                }
                return '';
            }
            if (str_starts_with($placeholder[1], 'query:')) {
                [, $names, $path] = explode(':', $placeholder[1]);
                $query = [];
                foreach (array_reverse($bodies) as $body) {
                    $body = str_replace(['\\/', '&amp;', '\\u0026'], ['/', '&', '&'], $body);
                    if (preg_match('#' . preg_quote($path, '#') . '\\?([^"\'\\s<]*)#', $body, $matches)) {
                        parse_str($matches[1], $query);
                        break;
                    }
                }
                return http_build_query(array_intersect_key($query, array_flip(explode(',', $names))));
            }
            if (str_starts_with($placeholder[1], 'url:')) {
                foreach (array_reverse($bodies) as $body) {
                    $body = str_replace(['\\/', '&amp;', '\\u0026'], ['/', '&', '&'], $body);
                    if (preg_match_all('#' . preg_quote(substr($placeholder[1], 4), '#') . '\\?[^"\'\\s<]*#', $body, $matches)) {
                        return end($matches[0]);
                    }
                }
                return '';
            }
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

    /**
     * The uploaded files of a step.
     */
    protected function uploadedFiles(array $files): array
    {
        return [];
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

    protected function observedTables(): array
    {
        $connection = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
        $tables = [];
        // Only SQLite keeps the order in which sessions were created
        $sessions = $connection->getDatabasePlatform() instanceof \Doctrine\DBAL\Platforms\SQLitePlatform ? 'rowid' : 'ses_id';
        foreach (['be_sessions' => $sessions, 'sys_log' => 'uid', 'be_users' => 'uid', 'sys_registry' => 'uid'] as $table => $order) {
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

    protected function environment(): array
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
        $schema = \TYPO3\CMS\RustOracle\Schema\StoredSchema::statements($connection);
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
            'sites' => ['modules' => file_get_contents($this->instancePath . '/typo3conf/sites/modules/config.yaml')],
            'files' => self::FILES,
            'backendIconsCacheIdentifier' => $this->get(IconRegistry::class)->getBackendIconsCacheIdentifier(),
            'javaScriptLanguageDomainCacheIdentifier' => $cacheIdentifier->withAdditionalHashedIdentifier('JavaScriptLanguageDomain')->toString(),
            'importMaps' => $importMaps,
            'tca' => $GLOBALS['TCA'],
            'confVars' => [
                'FE' => $GLOBALS['TYPO3_CONF_VARS']['FE'],
                'BE' => $GLOBALS['TYPO3_CONF_VARS']['BE'],
                'SYS' => $GLOBALS['TYPO3_CONF_VARS']['SYS'],
                'GFX' => $GLOBALS['TYPO3_CONF_VARS']['GFX'],
                'EXTENSIONS' => $GLOBALS['TYPO3_CONF_VARS']['EXTENSIONS'] ?? [],
                'EXTCONF' => ['backend' => $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['backend'] ?? []],
                'LANG' => $GLOBALS['TYPO3_CONF_VARS']['LANG'] ?? [],
            ],
        ];
    }
}

/**
 * `ConsoleOutput` that keeps what is written.
 */
final class MemoryConsoleOutput extends \Symfony\Component\Console\Output\StreamOutput implements \Symfony\Component\Console\Output\ConsoleOutputInterface
{
    private \Symfony\Component\Console\Output\OutputInterface $errors;
    private array $sections = [];

    public function __construct()
    {
        parent::__construct(fopen('php://memory', 'w+b'));
        $this->errors = new \Symfony\Component\Console\Output\StreamOutput(fopen('php://memory', 'w+b'));
    }

    public function getErrorOutput(): \Symfony\Component\Console\Output\OutputInterface
    {
        return $this->errors;
    }

    public function setErrorOutput(\Symfony\Component\Console\Output\OutputInterface $error): void
    {
        $this->errors = $error;
    }

    public function section(): \Symfony\Component\Console\Output\ConsoleSectionOutput
    {
        return new \Symfony\Component\Console\Output\ConsoleSectionOutput($this->getStream(), $this->sections, $this->getVerbosity(), $this->isDecorated(), $this->getFormatter());
    }

    public function setDecorated(bool $decorated): void
    {
        parent::setDecorated($decorated);
        $this->errors->setDecorated($decorated);
    }

    public function setVerbosity(int $level): void
    {
        parent::setVerbosity($level);
        $this->errors->setVerbosity($level);
    }

    public function fetch(): string
    {
        return stream_get_contents($this->getStream(), -1, 0);
    }

    public function fetchErrors(): string
    {
        return stream_get_contents($this->errors->getStream(), -1, 0);
    }
}
