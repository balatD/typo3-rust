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
use TYPO3\CMS\Core\Error\Http\StatusException;
use TYPO3\CMS\Core\Core\ClassLoadingInformation;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Core\RequestId;
use TYPO3\CMS\Core\Package\Cache\PackageDependentCacheIdentifier;
use TYPO3\CMS\Core\Page\ImportMapFactory;
use TYPO3\CMS\Core\Crypto\PasswordHashing\Argon2idPasswordHash;
use TYPO3\CMS\Core\Crypto\PasswordHashing\Argon2iPasswordHash;
use TYPO3\CMS\Core\Crypto\PasswordHashing\BcryptPasswordHash;
use TYPO3\CMS\Core\Crypto\PasswordHashing\BlowfishPasswordHash;
use TYPO3\CMS\Core\Crypto\PasswordHashing\InvalidPasswordHashException;
use TYPO3\CMS\Core\Crypto\PasswordHashing\Md5PasswordHash;
use TYPO3\CMS\Core\Crypto\PasswordHashing\PasswordHashFactory;
use TYPO3\CMS\Core\Crypto\PasswordHashing\Pbkdf2PasswordHash;
use TYPO3\CMS\Core\Crypto\PasswordHashing\PhpassPasswordHash;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Http\Application;
use TYPO3\CMS\Core\Http\MiddlewareStackResolver;
use TYPO3\CMS\Core\Http\ServerRequest;
use TYPO3\CMS\Core\Imaging\IconRegistry;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\TestingFramework\Core\Functional\Framework\FrameworkState;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

require_once __DIR__ . '/../../schema/oracle/StoredSchema.php';
require_once __DIR__ . '/../../schema/oracle/DataSetsOfTheSystem.php';

/**
 * Records backend requests (login screen, login, logout) through TYPO3's `Core\Http\Application`
 * with the database changes they cause, plus password hash verification for every hash format.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/BackendLoginOracleTest.php
 */
class BackendLoginOracleTest extends FunctionalTestCase
{
    protected const FIXTURE = 'backend-login.json';

    use \TYPO3\CMS\RustOracle\Schema\DataSetsOfTheSystem;

    protected array $configurationToUseInTestInstance = [
        'SYS' => [
            'sitename' => 'Rust & "Oracle"',
        ],
    ];

    private const PASSWORD = 'password';

    private static array $environment = [];
    private static array $scenarios = [];
    private static array $hashes = [];

    public static function scenarios(): \Generator
    {
        $https = 'https://localhost';
        $login = [
            'login_status' => 'login',
            'username' => 'admin',
            'p_field' => '',
            'userident' => self::PASSWORD,
            'loginRefresh' => '',
            '__RequestToken' => '{requestToken}',
            'commandLI' => '',
        ];
        $loginUrl = $https . '/typo3/login?loginProvider=1433416747';
        $loginPage = ['GET', $https . '/typo3/login'];
        $post = static fn(array $body, string $url = ''): array => ['POST', $url ?: 'https://localhost/typo3/login?loginProvider=1433416747', ['body' => $body]];

        yield 'login page' => [[$loginPage]];
        yield 'backend entry point' => [[['GET', $https . '/typo3/']]];
        yield 'backend entry point without slash' => [[['GET', $https . '/typo3']]];
        yield 'index.php' => [[['GET', $https . '/typo3/index.php']]];
        yield 'login page over http' => [[['GET', 'http://localhost/typo3/login']]];
        yield 'login page with port' => [[['GET', 'http://localhost:8080/typo3/login']]];
        yield 'login page german' => [[['GET', $https . '/typo3/login', ['headers' => ['Accept-Language' => 'de-DE,de;q=0.9,en;q=0.8']]]]];
        yield 'login page french without labels' => [[['GET', $https . '/typo3/login', ['headers' => ['Accept-Language' => 'fr-CH, fr;q=0.9']]]]];
        yield 'login page unknown language' => [[['GET', $https . '/typo3/login', ['headers' => ['Accept-Language' => 'xx']]]]];
        yield 'login page with preset credentials' => [[['GET', $https . '/typo3/login?u=admin&p=se<c>ret']]];
        yield 'login page with preset credentials over http' => [[['GET', 'http://localhost/typo3/login?u=admin&p=secret']]];
        yield 'login page with login provider' => [[['GET', $https . '/typo3/login?loginProvider=1433416747']]];
        yield 'login page with unknown login provider' => [[['GET', $https . '/typo3/login?loginProvider=123']]];
        yield 'login page with login provider cookie' => [[['GET', $https . '/typo3/login', ['cookies' => ['be_lastLoginProvider' => '1433416747']]]]];
        yield 'login page with cross-site referrer' => [[['GET', $https . '/typo3/login', ['headers' => ['Referer' => 'https://example.com/']]]]];
        yield 'login page with same-site referrer' => [[['GET', $https . '/typo3/login', ['headers' => ['Referer' => 'https://localhost/other']]]]];
        yield 'login page with redirect' => [[['GET', $https . '/typo3/login?redirect=main&redirectParams=' . rawurlencode('foo=bar&baz[0]=1')]]];
        yield 'login page with unknown redirect' => [[['GET', $https . '/typo3/login?redirect=does_not_exist']]];
        yield 'login refresh page' => [[['GET', $https . '/typo3/login?loginRefresh=1']]];
        yield 'login frame' => [[['GET', $https . '/typo3/login/frame']]];
        yield 'login page with extension configuration' => [[$loginPage], [
            'EXTENSIONS' => [
                'backend' => [
                    'loginLogo' => 'EXT:backend/Resources/Public/Images/typo3_orange.svg',
                    'loginLogoAlt' => 'Logo "alt"',
                    'loginHighlightColor' => '#abcdef',
                    'loginBackgroundImage' => 'EXT:backend/Resources/Public/Images/Backend/typo3-topbar@2x.png',
                    'loginFootnote' => 'Footnote <b>&</b>',
                    'backendFavicon' => 'EXT:backend/Resources/Public/Icons/favicon.ico',
                ],
            ],
        ]];
        yield 'login page with external logo' => [[$loginPage], [
            'EXTENSIONS' => ['backend' => ['loginLogo' => 'https://example.com/logo.png', 'loginHighlightColor' => 'red;}']],
        ]];
        yield 'login page with referrer check' => [[$loginPage], ['SYS' => ['features' => ['security.backend.enforceReferrer' => true]]]];
        yield 'login page in development context' => [[$loginPage], ['BE' => ['debug' => true]]];
        yield 'unknown backend route' => [[['GET', $https . '/typo3/does/not/exist']]];
        yield 'main without login' => [[['GET', $https . '/typo3/main']]];
        yield 'module without login' => [[['GET', $https . '/typo3/module/web/layout?id=1']]];
        yield 'ajax route without login' => [[['GET', $https . '/typo3/ajax/context-menu']]];
        yield 'logout without login' => [[['GET', $https . '/typo3/logout']]];
        yield 'login timed out ajax' => [[['GET', $https . '/typo3/ajax/login/timedout']]];
        yield 'request token endpoint' => [[['POST', $https . '/typo3/login/request-token']]];
        yield 'request token endpoint with GET' => [[['GET', $https . '/typo3/login/request-token']]];

        yield 'successful login' => [[
            $loginPage,
            $post($login),
            ['GET', $https . '/typo3/login'],
            ['GET', $https . '/typo3/'],
            ['GET', $https . '/typo3/login?redirect=does_not_exist'],
        ]];
        yield 'successful login over http' => [[
            ['GET', 'http://localhost/typo3/login'],
            $post($login, 'http://localhost/typo3/login?loginProvider=1433416747'),
            ['GET', 'http://localhost/typo3/login'],
        ]];
        yield 'successful login of an editor' => [[$loginPage, $post(['username' => 'editor'] + $login)]];
        yield 'successful login with redirect' => [[
            ['GET', $https . '/typo3/login?redirect=main&redirectParams=' . rawurlencode('foo=bar')],
            $post($login, $https . '/typo3/login?loginProvider=1433416747&redirect=main&redirectParams=foo%3Dbar'),
        ]];
        yield 'successful login with whitespace around the username' => [[$loginPage, $post(['username' => ' admin '] + $login)]];
        yield 'login refresh after login' => [[
            $loginPage,
            $post($login),
            ['GET', $https . '/typo3/login?loginRefresh=1'],
        ]];
        yield 'wrong password' => [[$loginPage, $post(['userident' => 'wrong'] + $login)]];
        yield 'empty password' => [[$loginPage, $post(['userident' => ''] + $login)]];
        yield 'unknown user' => [[$loginPage, $post(['username' => 'nobody'] + $login)]];
        yield 'disabled user' => [[$loginPage, $post(['username' => 'disabled'] + $login)]];
        yield 'expired user' => [[$loginPage, $post(['username' => 'expired'] + $login)]];
        yield 'deleted user' => [[$loginPage, $post(['username' => 'deleted'] + $login)]];
        yield 'missing request token' => [[$loginPage, $post(['__RequestToken' => ''] + $login)]];
        yield 'invalid request token' => [[$loginPage, $post(['__RequestToken' => 'invalid'] + $login)]];
        yield 'request token without nonce cookie' => [[$loginPage, ['POST', $loginUrl, ['body' => $login, 'cookies' => []]]]];
        yield 'login with GET parameters' => [[$loginPage, ['GET', $https . '/typo3/login?login_status=login&username=admin&userident=password']]];
        yield 'repeated failed logins' => [[
            $loginPage,
            $post(['userident' => 'wrong1'] + $login),
            $post(['userident' => 'wrong2'] + $login),
            $post(['userident' => 'wrong3'] + $login),
            $post(['userident' => 'wrong4'] + $login),
            $post(['userident' => 'wrong5'] + $login),
            $post(['userident' => 'wrong6'] + $login),
        ]];
        yield 'logout' => [[
            $loginPage,
            $post($login),
            ['GET', $https . '/typo3/logout'],
            ['GET', $https . '/typo3/main'],
            ['GET', $https . '/typo3/main?token={token:/typo3/main}', ['headers' => ['Referer' => 'https://localhost/typo3/main'], 'compare' => false]],
        ]];
        yield 'logout with token' => [[
            $loginPage,
            $post($login),
            ['GET', $https . '/typo3/login?loginRefresh=1'],
            ['GET', $https . '/typo3/logout?token={token:/typo3/logout}'],
            ['GET', $https . '/typo3/login'],
        ], ['BE' => ['passwordReset' => false]]];
        yield 'logout by form' => [[
            $loginPage,
            $post($login),
            ['POST', $https . '/typo3/login', ['body' => ['login_status' => 'logout']]],
            ['GET', $https . '/typo3/login'],
        ]];
        yield 'invalid session cookie' => [[
            $loginPage,
            $post($login),
            ['GET', $https . '/typo3/login', ['cookies' => ['be_typo_user' => 'invalid']]],
        ]];
        yield 'ip locked session' => [[
            $loginPage,
            $post($login),
            ['GET', $https . '/typo3/login', ['server' => ['REMOTE_ADDR' => '10.0.0.1']]],
            ['GET', $https . '/typo3/login', ['server' => ['REMOTE_ADDR' => '127.0.0.9']]],
        ], ['BE' => ['lockIP' => 3]]];
        yield 'timed out session' => [[
            $loginPage,
            $post($login),
            ['GET', $https . '/typo3/login', ['ageSessions' => 3700]],
        ], ['BE' => ['sessionTimeout' => 3600]]];
        yield 'session timestamp update' => [[
            $loginPage,
            $post($login),
            ['GET', $https . '/typo3/login', ['ageSessions' => 120]],
        ]];
        yield 'ajax login' => [[
            $loginPage,
            $post($login),
            ['POST', $https . '/typo3/login/request-token', ['ageSessions' => 30000]],
            ['POST', $https . '/typo3/ajax/login', ['body' => $login]],
            ['GET', $https . '/typo3/ajax/login/timedout'],
            ['POST', $https . '/typo3/ajax/login/refresh'],
            ['POST', $https . '/typo3/ajax/logout'],
        ]];
        yield 'ajax login with wrong password' => [[
            $loginPage,
            ['POST', $https . '/typo3/ajax/login', ['body' => ['userident' => 'wrong'] + $login]],
        ]];
        foreach (self::hashClasses() as $name => $class) {
            yield 'login with ' . $name . ' hash' => [[$loginPage, $post(['username' => 'hashed'] + $login)], [], $class];
        }
        yield 'login with unknown hash format' => [[$loginPage, $post(['username' => 'hashed'] + $login)], [], 'plain'];
        yield 'login with bcrypt as default hash' => [[$loginPage, $post($login)], [
            'BE' => ['passwordHashing' => ['className' => BcryptPasswordHash::class, 'options' => []]],
        ]];
    }

    /**
     * @return array<string, class-string>
     */
    private static function hashClasses(): array
    {
        return [
            'argon2i' => Argon2iPasswordHash::class,
            'argon2id' => Argon2idPasswordHash::class,
            'bcrypt' => BcryptPasswordHash::class,
            'pbkdf2' => Pbkdf2PasswordHash::class,
            'phpass' => PhpassPasswordHash::class,
            'blowfish' => BlowfishPasswordHash::class,
            'md5' => Md5PasswordHash::class,
        ];
    }

    protected function setUp(): void
    {
        parent::setUp();
        $this->copyDirectory(__DIR__ . '/L10n', Environment::getLabelsPath());
    }

    protected function tearDown(): void
    {
        @unlink($this->additionalConfigurationFile());
        parent::tearDown();
    }

    #[DataProvider('scenarios')]
    #[Test]
    public function record(array $steps, array $configuration = [], string $hashedUserHash = ''): void
    {
        $this->get(CacheManager::class)->getCache('ratelimiter')->flush();
        $this->importCSVDataSet(__DIR__ . '/Fixtures/be_users.csv');
        $defaultHash = GeneralUtility::makeInstance(PasswordHashFactory::class)->getDefaultHashInstance('BE')->getHashedPassword(self::PASSWORD);
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('be_users');
        $connection->update('be_users', ['password' => $defaultHash], ['username' => 'admin']);
        $connection->update('be_users', ['password' => $defaultHash], ['username' => 'editor']);
        $connection->update('be_users', ['password' => $defaultHash], ['username' => 'disabled']);
        $connection->update('be_users', ['password' => $defaultHash], ['username' => 'expired']);
        $connection->update('be_users', ['password' => $defaultHash], ['username' => 'deleted']);
        $hashed = match ($hashedUserHash) {
            '' => $defaultHash,
            'plain' => self::PASSWORD,
            default => GeneralUtility::makeInstance($hashedUserHash)->getHashedPassword(self::PASSWORD),
        };
        $connection->update('be_users', ['password' => $hashed], ['username' => 'hashed']);
        if ($configuration !== []) {
            file_put_contents(
                $this->additionalConfigurationFile(),
                "<?php\n\$GLOBALS['TYPO3_CONF_VARS'] = array_replace_recursive(\$GLOBALS['TYPO3_CONF_VARS'], "
                . var_export($configuration, true) . ");\n"
            );
        }

        $database = $this->databaseContents();
        $jar = [];
        $recorded = [];
        $bodies = [];
        foreach ($steps as $step) {
            [$method, $url] = $step;
            $options = $step[2] ?? [];
            if (isset($options['ageSessions'])) {
                $this->get(ConnectionPool::class)->getConnectionForTable('be_sessions')
                    ->executeStatement('UPDATE be_sessions SET ses_tstamp = ses_tstamp - ' . (int)$options['ageSessions']);
            }
            $template = [
                'url' => $url,
                'body' => $options['body'] ?? null,
                'cookies' => array_key_exists('cookies', $options) ? $options['cookies'] : null,
            ];
            $body = $this->resolvePlaceholders($options['body'] ?? null, $bodies);
            $url = $this->resolvePlaceholders($url, $bodies);
            $cookies = array_key_exists('cookies', $options) ? $options['cookies'] + ($options['cookies'] === [] ? [] : $jar) : $jar;
            $request = [
                'method' => $method,
                'url' => $url,
                'headers' => $options['headers'] ?? [],
                'server' => $options['server'] ?? [],
                'cookies' => $cookies,
                'body' => $body,
                'template' => $template,
                'ageSessions' => $options['ageSessions'] ?? 0,
                'compare' => $options['compare'] ?? true,
            ];
            $response = $this->executeBackendRequest($request);
            $jar = $this->updateJar($jar, $response['headers']['Set-Cookie'] ?? []);
            $bodies[] = $response['body'] . "\n" . implode("\n", $response['headers']['location'] ?? []);
            $recorded[] = [
                'request' => $request,
                'response' => $response,
                'database' => $this->observedTables(),
            ];
        }

        self::$scenarios[$this->dataName()] = [
            'configuration' => $configuration,
            'database' => $database,
            'steps' => $recorded,
        ];
        if (self::$hashes === []) {
            self::$hashes = $this->recordHashes();
        }
        self::$environment = $this->environment();
        self::assertTrue(true);
    }

    public static function tearDownAfterClass(): void
    {
        parent::tearDownAfterClass();
        $json = json_encode(
            ['environment' => self::$environment, 'hashes' => self::$hashes, 'scenarios' => self::$scenarios],
            JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PARTIAL_OUTPUT_ON_ERROR
        );
        $root = rtrim(ORIGINAL_ROOT, '/');
        $json = str_replace([Environment::getProjectPath(), $root], ['/instance', '/repository'], $json);
        file_put_contents(__DIR__ . '/../tests/fixtures/' . static::FIXTURE, $json . "\n");
    }

    /**
     * Runs one request through the entry point of `index.php` with a fresh container, like
     * the testing framework's frontend sub-requests.
     */
    private function executeBackendRequest(array $request): array
    {
        $uri = new \TYPO3\CMS\Core\Http\Uri($request['url']);
        $query = [];
        parse_str($uri->getQuery(), $query);
        $headers = $request['headers'];
        $server = self::serverParams($request);
        FrameworkState::push();
        FrameworkState::reset();
        unset($GLOBALS['LANG']);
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
            $serverRequest = (new ServerRequest($uri, $request['method'], 'php://input', $headers, $server))
                ->withCookieParams($request['cookies'])
                ->withQueryParams($query);
            if ($request['body'] !== null) {
                $serverRequest = $serverRequest->withParsedBody($request['body']);
            }
            try {
                $response = $container->get(Application::class)->handle($serverRequest);
            } catch (StatusException $exception) {
                $response = $this->productionExceptionHandlerOutput($exception);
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
     * What `ProductionExceptionHandler::echoExceptionWeb()` sends for a client error: the
     * status of the exception and the error page; PHP adds its default content type.
     */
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
     * The server parameters a web server sets for the request (`$_SERVER`).
     */
    public static function serverParams(array $request): array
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

    /**
     * `{requestToken}` is the request token of the latest login form, `{token:<path>}` the route
     * token of the latest link to that path.
     */
    private function resolvePlaceholders(mixed $value, array $bodies): mixed
    {
        if (is_array($value)) {
            return array_map(fn(mixed $item): mixed => $this->resolvePlaceholders($item, $bodies), $value);
        }
        if (!is_string($value)) {
            return $value;
        }
        return preg_replace_callback('/\\{(requestToken|token:[^}]+)\\}/', static function (array $placeholder) use ($bodies): string {
            $pattern = $placeholder[1] === 'requestToken'
                ? '/(?:name="__RequestToken" value="|"requestToken":")([^"]*)"/'
                : '#' . preg_quote(substr($placeholder[1], 6), '#') . '\\?token=([0-9a-f]+)#';
            foreach (array_reverse($bodies) as $body) {
                if (preg_match($pattern, $body, $matches)) {
                    return $matches[1];
                }
            }
            return '';
        }, $value);
    }

    /**
     * Applies `Set-Cookie` headers to the cookies a browser would send next.
     */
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

    private function additionalConfigurationFile(): string
    {
        return $this->instancePath . '/typo3conf/system/additional.php';
    }

    /**
     * Hash strings of every format with the verification results of `PasswordHashFactory`.
     */
    private function recordHashes(): array
    {
        $factory = GeneralUtility::makeInstance(PasswordHashFactory::class);
        $passwords = ['password', '', 'pässwörd', "with\0null", str_repeat('long', 30)];
        $hashes = [];
        foreach (self::hashClasses() as $name => $class) {
            $options = match ($name) {
                'pbkdf2' => [[], ['hash_count' => 1000]],
                'phpass' => [[], ['hash_count' => 8]],
                'bcrypt' => [[], ['cost' => 10]],
                'blowfish' => [[], ['hash_count' => 5]],
                default => [[]],
            };
            foreach ($options as $option) {
                $instance = GeneralUtility::makeInstance($class, $option);
                foreach ($passwords as $password) {
                    try {
                        $hash = $instance->getHashedPassword($password);
                    } catch (\Throwable $e) {
                        $hash = null;
                    }
                    if ($hash === null) {
                        continue;
                    }
                    $hashes[] = $this->hashCase($factory, $name, $hash, $passwords);
                }
            }
        }
        foreach (['', 'plain', '$argon2i$v=19$m=65536,t=16,p=1$broken', '$2y$12$tooshort', '$P$Btooshort', '$pbkdf2-sha256$25000$abc$def', '$1$abc$def', '$2a$07$abcdefghijklmnopqrstuu'] as $hash) {
            $hashes[] = $this->hashCase($factory, 'invalid', $hash, $passwords);
        }
        return $hashes;
    }

    private function hashCase(PasswordHashFactory $factory, string $name, string $hash, array $passwords): array
    {
        try {
            $instance = $factory->get($hash, 'BE');
            $class = get_class($instance);
            $checks = [];
            foreach ($passwords as $password) {
                $checks[] = $instance->checkPassword($password, $hash);
            }
            $updateNeeded = $instance->isHashUpdateNeeded($hash);
        } catch (InvalidPasswordHashException $e) {
            $class = null;
            $checks = [];
            $updateNeeded = null;
        }
        return [
            'format' => $name,
            'hash' => $hash,
            'class' => $class,
            'passwords' => $passwords,
            'checks' => $checks,
            'updateNeeded' => $updateNeeded,
        ];
    }

    private function observedTables(): array
    {
        $connection = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
        $tables = [];
        foreach (['be_sessions' => 'ses_id', 'sys_log' => 'uid', 'be_users' => 'uid', 'sys_registry' => 'uid'] as $table => $order) {
            $queryBuilder = $connection->createQueryBuilder();
            $queryBuilder->getRestrictions()->removeAll();
            $columns = $table === 'be_users' ? ['uid', 'username', 'password', 'lastlogin', 'uc', 'user_settings'] : ['*'];
            $tables[$table] = $queryBuilder->select(...$columns)->from($table)->orderBy($order)->executeQuery()->fetchAllAssociative();
        }
        return $tables;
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
            ],
            'routes' => $routes,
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

    private function copyDirectory(string $source, string $target): void
    {
        $iterator = new \RecursiveIteratorIterator(new \RecursiveDirectoryIterator($source, \FilesystemIterator::SKIP_DOTS), \RecursiveIteratorIterator::SELF_FIRST);
        foreach ($iterator as $file) {
            $destination = $target . '/' . substr($file->getPathname(), strlen($source) + 1);
            if ($file->isDir()) {
                GeneralUtility::mkdir_deep($destination);
            } else {
                copy($file->getPathname(), $destination);
            }
        }
    }
}
