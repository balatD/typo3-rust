<?php

declare(strict_types=1);

namespace TYPO3\CMS\FrontendLogin\Controller {
    /**
     * The random delay of the recovery: only that it would happen is recorded.
     */
    function usleep(int $microseconds): void
    {
        \TYPO3\CMS\RustOracle\Frontend\FeloginOracleTest::$delayed = $microseconds >= 200000 && $microseconds <= 3000000;
    }
}

namespace TYPO3\CMS\RustOracle\Frontend {

    use Psr\Http\Message\ResponseInterface;
    use Psr\Http\Message\ServerRequestInterface;
    use TYPO3\CMS\Core\Core\Environment;
    use TYPO3\CMS\Core\Package\PackageManager;
    use TYPO3\CMS\Core\Utility\GeneralUtility;
    use TYPO3\CMS\Frontend\Http\Application;
    use TYPO3\CMS\FrontendLogin\Configuration\RecoveryConfiguration;
    use TYPO3\CMS\FrontendLogin\Controller\PasswordRecoveryController;
    use TYPO3\CMS\RustOracle\Extbase\ExtbaseRecording;

    require_once __DIR__ . '/../../frontend/oracle/FrontendLoginOracleTest.php';
    require_once __DIR__ . '/../../extbase/oracle/ExtbaseRecording.php';
    require_once __DIR__ . '/Extensions/rust_oracle_felogin/Classes/EventListener/EventRecorder.php';
    require_once __DIR__ . '/Extensions/rust_oracle_felogin/Classes/EventListener/PageCacheIdentifier.php';

    /**
     * Records requests of the login plugin: login, logout, redirects, the recovery of passwords with
     * its mails and the events, with the users, sessions and mails after each request.
     *
     * Usage: Build/Scripts/rustFunctionalOracle.sh crates/felogin/oracle/FeloginOracleTest.php
     */
    final class FeloginOracleTest extends FrontendLoginOracleTest
    {
        use ExtbaseRecording;

        protected const FIXTURE = '../../../felogin/tests/fixtures/felogin.json';

        private const KEY = '1234123412341234123412341234123412341234123412341234123412341234';
        private const NAMESPACE = 'tx_felogin_login';
        private const SETTINGS = 'plugin.tx_felogin_login.settings.';
        /** Any random part does, the user has the signature of the whole hash. */
        private const HASH = '9999999999|0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef';
        private const EXPIRED_HASH = '1000000000|0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef';

        public static bool $delayed = false;

        protected array $coreExtensionsToLoad = ['fluid_styled_content', 'felogin'];

        protected array $testExtensionsToLoad = ['crates/felogin/oracle/Extensions/rust_oracle_felogin'];

        protected array $configurationToUseInTestInstance = [
            'SYS' => [
                'encryptionKey' => self::KEY,
                'sitename' => 'Oracle & Söhne',
                'caching' => [
                    'cacheConfigurations' => [
                        'pages' => ['backend' => \TYPO3\CMS\Core\Cache\Backend\Typo3DatabaseBackend::class],
                    ],
                ],
            ],
            'MAIL' => [
                'transport' => 'mbox',
                'defaultMailFromAddress' => 'typo3@example.com',
                'defaultMailFromName' => 'TYPO3 Oracle',
            ],
        ];

        protected function setUp(): void
        {
            $this->configurationToUseInTestInstance['MAIL']['transport_mbox_file'] = self::mbox();
            parent::setUp();
        }

        private static function mbox(): string
        {
            return static::getInstancePath() . '/typo3temp/var/log/mails.mbox';
        }

        protected function importFixtures(): void
        {
            GeneralUtility::mkdir_deep(dirname(self::mbox()));
            @unlink(self::mbox());
            $this->importCSVDataSet(__DIR__ . '/Fixtures/database.csv');
            // A site in a subdirectory with the site set and its settings.
            $this->writeSiteConfiguration(
                'second',
                $this->buildSiteConfiguration(50, 'http://second.local/sub/'),
                [$this->buildDefaultLanguageConfiguration('EN', '/')],
                [],
                ['typo3/fluid-styled-content', 'typo3/felogin', 'typo3/email'],
            );
            $directory = $this->instancePath . '/typo3conf/sites/second/';
            copy(__DIR__ . '/Extensions/rust_oracle_felogin/Configuration/TypoScript/setup.typoscript', $directory . 'setup.typoscript');
            file_put_contents($directory . 'settings.yaml', implode("\n", [
                'felogin:',
                "  pid: '20'",
                '  recursive: "1"',
                '  showForgotPassword: true',
                '  redirectMode: getpost,referer',
                '  dateFormat: "D, d M Y"',
                '  email:',
                '    templateName: Custom',
                'email:',
                '  format: plain',
                '  templateRootPaths:',
                '    - EXT:rust_oracle_felogin/Resources/Private/Email/',
                '',
            ]));
        }

        /**
         * The tests run on the command line, where flash messages render as plain text.
         */
        protected function handle(Application $application, ServerRequestInterface $request): ResponseInterface
        {
            $initialize = static fn(bool $cli) => Environment::initialize(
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
            $initialize(false);
            self::$delayed = false;
            // The validation of "#top", "?x=1" and "http:/host" reads parts such addresses do not have.
            set_error_handler(static fn(): bool => true, E_WARNING);
            try {
                $response = parent::handle($application, $request);
                return self::$delayed ? $response->withHeader('X-Oracle-Delayed', '1') : $response;
            } finally {
                restore_error_handler();
                $initialize(true);
            }
        }

        protected function observedTables(): array
        {
            $rows = fn(string $query): array => $this->connection()->executeQuery($query)->fetchAllAssociative();
            return parent::observedTables() + [
                'mails' => is_file(self::mbox()) ? file_get_contents(self::mbox()) : '',
                'hashes' => $rows('SELECT uid, tstamp, felogin_forgotHash FROM fe_users ORDER BY uid'),
                'events' => $rows('SELECT * FROM tx_rustoraclefelogin_event ORDER BY uid'),
            ];
        }

        /**
         * The link of the latest mail or its hash.
         */
        protected static function mailPart(string $part): string
        {
            $mails = quoted_printable_decode(file_get_contents(self::mbox()));
            preg_match_all('#https?://[^\s"<]*tx_felogin_login[^\s"<]*#', $mails, $matches);
            $url = htmlspecialchars_decode(end($matches[0]));
            parse_str((string)parse_url($url, PHP_URL_QUERY), $query);
            return $part === 'url' ? $url : $query[self::NAMESPACE]['hash'];
        }

        protected function environment(): array
        {
            $environment = parent::environment();
            $environment['confVars']['MAIL'] = $GLOBALS['TYPO3_CONF_VARS']['MAIL'];
            $environment['confVars']['EXTENSIONS'] = $GLOBALS['TYPO3_CONF_VARS']['EXTENSIONS'];
            $environment['confVars']['EXTCONF']['extbase'] = $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['extbase'];
            return $environment + ['persistenceClasses' => self::persistenceClasses($this->get(PackageManager::class))];
        }

        public static function scenarios(): \Generator
        {
            yield from self::formScenarios();
            yield from self::credentialScenarios();
            yield from self::redirectScenarios();
            yield from self::recoveryScenarios();
            yield from self::mailScenarios();
            yield from self::hashScenarios();
            yield from self::passwordScenarios();
            yield from self::eventScenarios();
            yield from self::secondSiteScenarios();
            yield from self::errorPageScenarios();
        }

        private static function settings(array $settings): array
        {
            $lines = [];
            foreach ($settings as $name => $value) {
                $lines[] = self::SETTINGS . $name . ' = ' . $value;
            }
            return $lines;
        }

        /**
         * A request of the login page with parameters of the plugin.
         */
        private static function plugin(array $parameters, array $options = [], string $path = '/login', int $page = 4): array
        {
            return self::get_($path . '?{cHash:id=' . $page . '&' . http_build_query([self::NAMESPACE => $parameters], '', '&', PHP_QUERY_RFC3986) . '}', $options);
        }

        private static function form(array $options = []): array
        {
            return self::get_('/login', $options);
        }

        /**
         * The login page with parameters in its address.
         */
        private static function linked(string $query, array $options = []): array
        {
            return self::get_('/login?{cHash:id=4&' . $query . '}', $options);
        }

        /**
         * What the login form submits.
         */
        private static function signIn(string $user = 'member', array $body = [], array $options = [], string $path = '/login'): array
        {
            $referrer = [];
            foreach (['@extension', '@controller', '@action', 'arguments', '@request'] as $name) {
                $referrer[$name] = '{field:__referrer[' . $name . ']}';
            }
            return self::post($body + [
                '__referrer' => $referrer,
                '__trustedProperties' => '{field:__trustedProperties}',
            ] + ['user' => $user] + self::LOGIN, $options, $path);
        }

        private static function signOut(array $body = [], array $options = [], string $path = '/login'): array
        {
            return self::post($body + ['logintype' => 'logout'], $options, $path);
        }

        /**
         * A form of the password recovery.
         */
        private static function submit(string $action, array $body, array $options = [], string $path = '/login', int $page = 4): array
        {
            $field = static fn(string $name): string => '{field:' . self::NAMESPACE . $name . '}';
            $referrer = [];
            foreach (['@extension', '@controller', '@action', 'arguments', '@request'] as $name) {
                $referrer[$name] = $field('[__referrer][' . $name . ']');
            }
            return [
                'method' => 'POST',
                'body' => [self::NAMESPACE => $body + ['__referrer' => $referrer, '__trustedProperties' => $field('[__trustedProperties]')]],
            ] + self::plugin(['action' => $action, 'controller' => 'PasswordRecovery'], $options, $path, $page);
        }

        private static function recoveryForm(array $options = []): array
        {
            return self::plugin(['action' => 'recovery', 'controller' => 'PasswordRecovery'], $options);
        }

        private static function recover(string|array $user, array $options = []): array
        {
            return self::submit('recovery', ['userIdentifier' => $user], $options);
        }

        private static function changeForm(string|array $hash = self::HASH, array $options = []): array
        {
            return self::plugin(['action' => 'showChangePassword', 'controller' => 'PasswordRecovery', 'hash' => $hash], $options);
        }

        private static function change(string|array $password, string|array|null $repeated = null, array $body = [], array $options = []): array
        {
            return self::submit('changePassword', $body + ['newPass' => $password, 'newPassRepeat' => $repeated ?? $password, 'hash' => '{field:' . self::NAMESPACE . '[hash]}'], $options);
        }

        /**
         * A request of the link in the latest mail.
         */
        private static function mailed(array $options = []): array
        {
            return ['method' => 'GET', 'url' => '{mail:url}'] + $options;
        }

        private static function signature(string $hash): string
        {
            return hash_hmac('sha3-256', $hash, self::KEY . PasswordRecoveryController::class);
        }

        /**
         * The statement that gives a user a recovery hash.
         */
        private static function provide(string $hash = self::HASH, int $user = 1): string
        {
            return "UPDATE fe_users SET felogin_forgotHash = '" . self::signature($hash) . "' WHERE uid = " . $user;
        }

        private static function flexForm(array $settings): string
        {
            $xml = '<?xml version="1.0" encoding="utf-8" standalone="yes" ?><T3FlexForms><data><sheet index="sDEF"><language index="lDEF">';
            foreach ($settings as $name => $value) {
                $xml .= '<field index="settings.' . $name . '"><value index="vDEF">' . htmlspecialchars((string)$value) . '</value></field>';
            }
            return "UPDATE tt_content SET pi_flexform = '" . $xml . "</language></sheet></data></T3FlexForms>' WHERE uid = 4";
        }

        private static function formScenarios(): \Generator
        {
            $all = self::settings(['showForgotPassword' => 1, 'showPermaLogin' => 1]);
            yield 'login page' => [[self::form(), self::form(['time' => 10])]];
            yield 'login page with all options' => [[self::form(), self::get_('/de/anmelden')], [], $all];
            yield 'login page in XHTML' => [[self::form(), self::recoveryForm()], [], [...$all, 'config.doctype = xhtml_strict']];
            foreach ([-1, 0, 1, 2] as $permalogin) {
                yield 'permanent login ' . $permalogin => [
                    [self::form(), self::signIn('member', ['permalogin' => '1']), self::form(), self::signOut()],
                    ['FE' => ['permalogin' => $permalogin, 'lifetime' => 86400]],
                    $all,
                ];
            }
            yield 'permanent login without lifetime' => [[self::form()], ['FE' => ['permalogin' => 0, 'lifetime' => 0]], $all];
            yield 'permanent login declined' => [
                [self::form(), self::signIn('member', ['permalogin' => '0'])],
                ['FE' => ['permalogin' => 1, 'lifetime' => 86400]],
                $all,
            ];
            yield 'permanent login hidden by the settings' => [[self::form()], ['FE' => ['permalogin' => 0, 'lifetime' => 86400]]];
            yield 'settings of the FlexForm' => [
                [self::form(), self::signIn('member', ['pass' => 'wrong']), self::signIn(), self::form(), self::signOut()],
                [],
                [],
                [self::flexForm([
                    'showForgotPassword' => 1,
                    'showLogoutFormAfterLogin' => 1,
                    'pages' => '20',
                    'welcome_header' => 'Hello & <b>welcome</b>',
                    'welcome_message' => 'Please log in',
                    'error_header' => 'Oh no',
                    'error_message' => '',
                    'status_header' => 'You are in',
                    'status_message' => 'Leave?',
                    'logout_header' => 'Gone',
                    'forgot_header' => 'Lost it?',
                ])],
            ];
            yield 'empty settings of the FlexForm' => [
                [self::form(), self::signIn(), self::form()],
                [],
                self::settings(['showForgotPassword' => 1, 'redirectMode' => 'login', 'redirectPageLogin' => 5]),
                [self::flexForm(['showForgotPassword' => 0, 'redirectMode' => '', 'redirectPageLogin' => '', 'pages' => '', 'recursive' => '0'])],
            ];
            yield 'constants' => [
                [self::form(), self::signIn('child')],
                [],
                [],
                ["UPDATE sys_template SET constants = 'styles.content.loginform {\n pid = 20\n recursive = 1\n showForgotPassword = 1\n}'"],
            ];
            yield 'own templates' => [
                [self::form(), self::signIn('member', ['pass' => 'wrong']), self::signIn()],
                [],
                [
                    'plugin.tx_felogin_login.view.templateRootPaths.20 = EXT:rust_oracle_felogin/Resources/Private/Templates/',
                    'plugin.tx_felogin_login.view.partialRootPaths.20 = EXT:rust_oracle_felogin/Resources/Private/Partials/',
                ],
            ];
            yield 'login page that shall not redirect to the referrer' => [
                [
                    self::plugin(['redirectReferrer' => 'off'], ['server' => ['HTTP_REFERER' => 'http://website.local/public']]),
                    self::plugin(['redirectReferrer' => 'other'], ['server' => ['HTTP_REFERER' => 'http://website.local/public']]),
                ],
                [],
                self::settings(['redirectMode' => 'referer']),
            ];
        }

        private static function credentialScenarios(): \Generator
        {
            yield 'login and logout' => [[
                self::form(),
                self::signIn(),
                self::get_('/members'),
                self::form(),
                self::plugin(['action' => 'overview']),
                self::signOut(),
                self::get_('/members'),
                self::form(),
            ]];
            yield 'login and logout in German' => [[
                self::get_('/de/anmelden'),
                self::signIn('member', ['pass' => 'wrong'], [], '/de/anmelden'),
                self::signIn('member', [], [], '/de/anmelden'),
                self::get_('/de/anmelden'),
                self::signOut([], [], '/de/anmelden'),
            ]];
            yield 'logout form after the login' => [
                [self::form(), self::signIn(), self::signOut()],
                [],
                self::settings(['showLogoutFormAfterLogin' => 1]),
            ];
            yield 'overview without a login' => [[self::plugin(['action' => 'overview']), self::plugin(['action' => 'overview', 'showLoginMessage' => '1'])]];
            yield 'overview with the message of a login' => [[self::form(), self::signIn(), self::plugin(['action' => 'overview', 'showLoginMessage' => '1'])]];
            yield 'action that is only a forward' => [[self::plugin(['action' => 'logout'])]];
            yield 'logout without a session' => [[self::signOut(), self::get_('/login?logintype=logout')]];
            yield 'login type of a link' => [[self::get_('/login?logintype=login'), self::get_('/login?logintype=other'), self::post(['logintype' => ''], [], '/login?logintype=logout')]];
            foreach (['nobody', 'disabled', 'deleted', 'expired', 'future', 'child', 'elsewhere', ''] as $user) {
                yield 'login refused: user "' . $user . '"' => [[self::form(), self::signIn($user), self::form()]];
            }
            yield 'login refused: wrong password' => [[self::form(), self::signIn('member', ['pass' => 'wrong']), self::form()]];
            yield 'login refused: missing request token' => [[self::form(), self::signIn('member', ['__RequestToken' => '']), self::form()]];
            yield 'login refused: changed request token' => [[self::form(), self::signIn('member', ['__RequestToken' => '{requestToken}x']), self::form()]];
            yield 'login refused: request token of another browser' => [[self::form(['browser' => 'other']), self::signIn(), self::form()]];
            // Without a token the storage pages are unknown, too: only the token may refuse here.
            foreach (['missing' => '', 'changed' => '{requestToken}x'] as $name => $token) {
                yield 'login on all pages refused: ' . $name . ' request token' => [
                    [self::form(), self::signIn('elsewhere', ['__RequestToken' => $token]), self::form()],
                    ['FE' => ['checkFeUserPid' => false]],
                ];
            }
            yield 'login on all pages refused: request token of another browser' => [
                [self::form(['browser' => 'other']), self::signIn('elsewhere'), self::form()],
                ['FE' => ['checkFeUserPid' => false]],
            ];
            yield 'login refused: request token used twice' => [[
                self::form(),
                self::signIn(),
                self::signOut(),
                self::signIn('member', ['__RequestToken' => '{requestToken:0}']),
            ]];
            yield 'login refused: too many attempts' => [[
                self::form(),
                self::signIn('member', ['pass' => 'wrong1']),
                self::signIn('member', ['pass' => 'wrong2']),
                self::signIn(),
            ], ['FE' => ['loginRateLimit' => 2]]];
            foreach (['1', '0'] as $recursive) {
                yield 'login with recursive storage pages ' . $recursive => [
                    [self::form(), self::signIn('child'), self::form(), self::signIn('elsewhere')],
                    [],
                    self::settings(['recursive' => $recursive]),
                ];
            }
            yield 'login with several storage pages' => [
                [self::form(), self::signIn('elsewhere'), self::signOut(), self::signIn('child')],
                [],
                self::settings(['pages' => '20, 22,,']),
            ];
            yield 'login without storage pages' => [[self::form(), self::signIn()], [], self::settings(['pages' => ''])];
            yield 'login without the check of storage pages' => [
                [self::form(), self::signIn('elsewhere')],
                ['FE' => ['checkFeUserPid' => false]],
            ];
        }

        private static function redirectScenarios(): \Generator
        {
            $scenario = static fn(array $settings, array ...$steps): array => [[self::form(), ...$steps], [], self::settings($settings)];
            foreach ([5, 0, 3, 8, 9, 4711] as $page) {
                yield 'redirect to page ' . $page . ' after login' => $scenario(['redirectMode' => 'login', 'redirectPageLogin' => $page], self::signIn());
                yield 'redirect to page ' . $page . ' after logout' => $scenario(['redirectMode' => 'logout', 'redirectPageLogout' => $page], self::signIn(), self::signOut());
                yield 'redirect to page ' . $page . ' after a failed login' => $scenario(
                    ['redirectMode' => 'loginError', 'redirectPageLoginError' => $page],
                    self::signIn('member', ['pass' => 'wrong']),
                    self::signIn(),
                );
            }
            yield 'redirect in German' => [
                [self::get_('/de/anmelden'), self::signIn('member', [], [], '/de/anmelden')],
                [],
                self::settings(['redirectMode' => 'login', 'redirectPageLogin' => 5]),
            ];
            foreach (['member', 'premium', 'redirected', 'names', 'nogroup'] as $user) {
                yield 'redirect of the user ' . $user => $scenario(['redirectMode' => 'userLogin'], self::signIn($user));
                yield 'redirect of the groups of ' . $user => $scenario(['redirectMode' => 'groupLogin'], self::signIn($user));
            }
            foreach (['0', '1'] as $first) {
                yield 'several redirect modes, first ' . $first => $scenario(
                    ['redirectMode' => 'unknown, login ,groupLogin,userLogin,logout,loginError', 'redirectFirstMethod' => $first, 'redirectPageLogin' => 5, 'redirectPageLogout' => 6, 'redirectPageLoginError' => 7],
                    self::signIn('premium', ['pass' => 'wrong']),
                    self::signIn('premium'),
                    self::signOut(),
                );
            }
            foreach (['redirectDisable' => '1', 'noredirect' => '1'] as $name => $value) {
                yield 'redirect disabled by the setting ' . $name => $scenario(
                    ['redirectMode' => 'login,getpost', 'redirectPageLogin' => 5, $name => $value],
                    self::signIn('member', ['redirect_url' => '/public']),
                    self::form(),
                );
            }
            yield 'redirect disabled by the request' => $scenario(
                ['redirectMode' => 'login,logout,getpost', 'redirectPageLogin' => 5, 'redirectPageLogout' => 6],
                self::linked('noredirect=1&redirect_url=/public'),
                self::signIn('member', ['noredirect' => '1']),
                self::linked('noredirect=1'),
                self::signOut(['noredirect' => '1']),
                self::linked('noredirect=2&redirect_url=/public'),
            );
            yield 'redirect without the mode getpost' => $scenario(['redirectMode' => 'login'], self::signIn('member', ['redirect_url' => '/public']));
            yield 'redirect during a session' => $scenario(
                ['redirectMode' => 'login,logout,getpost', 'redirectPageLogin' => 5, 'redirectPageLogout' => 6],
                self::signIn('member', ['noredirect' => '1']),
                self::linked('redirect_url=/public'),
                self::get_('/login?logintype=login'),
                self::post(['logintype' => 'login'], [], '/login'),
            );
            $urls = [
                '/public', '/', 'public', 'public?a=b&c=d#e', '/public?logintype=logout&x=1', '/public?x=1&logintype=logout', '../public', '/../public', '',
                '0', '/0', '#top', '?x=1', '?', '.', '//', '/index.php?id=2',
                'http://website.local/public', 'https://website.local/public', 'http://website.local', 'http://WEBSITE.local/public', 'website.local/public',
                'http://second.local/sub/login', 'https://second.local/anywhere', 'http://second.local', 'http://sub.second.local/', 'http://second.local.evil.example/',
                'http://evil.example/', 'https://evil.example', '//evil.example/', '///evil.example', '/\\evil.example', '\\\\evil.example', '/%09/evil.example', '%2F%2Fevil.example',
                "/\t/evil.example", " //evil.example", 'http:evil.example', 'http:/evil.example', 'http:///evil.example', 'http://website.local@evil.example/',
                'http://website.local:80@evil.example/', 'http://user@website.local/', 'http://website.local%2f@evil.example', 'http://website.local\\@evil.example/',
                'http://website.local.evil.example/', 'http://website.local:8080/public', 'http://second.local:8080/x', 'http://second.local@evil.example/',
                'http://evil.example/http://website.local/', 'http://evil.example#website.local/', 'http://evil.example?http://second.local/',
                'javascript:alert(1)', 'JaVaScRiPt:alert(1)', 'data:text/html,x', 'ftp://second.local/', 'mailto:me@website.local', '" onmouseover="alert(1)"', '<script>', "/public\n", "/public\r\nX-Injected: 1",
                'http://second.local/a b', 'http://second.local/ä', 'http://sec<>ond.local/', 'http://second.local\\x', '/ä', '/a:b', 'a:b', 'a*b', '%20/public', '%09/public', "http://second.local/x\n",
            ];
            $modes = ['redirect_url' => 'getpost', 'return_url' => 'getpost', 'referer' => 'referer'];
            foreach ($modes as $parameter => $mode) {
                yield 'addresses in ' . $parameter => [
                    array_map(static fn(string $url): array => self::post([$parameter => $url], [], '/login'), $urls),
                    [],
                    self::settings(['redirectMode' => $mode]),
                ];
            }
            $subdirectory = ['server' => ['SCRIPT_NAME' => '/sub/index.php']];
            yield 'addresses in a subdirectory' => [
                array_map(static fn(string $url): array => self::post(['redirect_url' => $url], $subdirectory, 'http://second.local/sub/login'), [
                    '/', '/sub', '/sub/', '/sub/public', '/public', '/sub/../public', '/sub/%2e%2e/public', 'public', '../public', '/subpublic', 'http://second.local/', 'http://second.local/sub/x', 'http://website.local/', 'http://evil.example/sub/',
                ]),
            ];
            // The directory of the instance counts as local, but not as part of the site.
            $instance = static::getInstancePath() . '/public';
            yield 'path of the instance as address' => [[self::post(['redirect_url' => $instance], $subdirectory, 'http://second.local/sub/login')]];
            // The host of the request is that of no site.
            $proxy = ['server' => ['SCRIPT_NAME' => '/sub/index.php', 'HTTP_HOST' => 'proxy.local']];
            yield 'addresses on the host of no site' => [
                array_map(static fn(string $url): array => self::post(['redirect_url' => $url], $proxy, 'http://second.local/sub/login'), [
                    'http://proxy.local/sub/x', 'https://proxy.local/sub/x', 'http://proxy.local/x', 'http://proxy.local', 'http://proxy.local.evil.example/sub/', 'http://proxy.local@evil.example/sub/', 'ftp://proxy.local/sub/x',
                ]),
            ];
            foreach ([
                '/public', 'http://website.local/public?logintype=logout&x=1', '/public?logintype=login', 'http://second.local/sub/', 'http://evil.example/', '//evil.example', '/\\evil.example', 'javascript:alert(1)', 'http://website.local@evil.example/', '0', '',
            ] as $url) {
                foreach ($modes as $parameter => $mode) {
                    yield 'login with ' . $parameter . ' ' . $url => $scenario(['redirectMode' => $mode], self::signIn('member', [$parameter => $url]));
                }
            }
            yield 'return_url and redirect_url' => $scenario(
                ['redirectMode' => 'getpost'],
                self::linked('return_url=/public&redirect_url=/welcome'),
                self::linked('return_url=http://evil.example/&redirect_url=/welcome'),
                self::post(['redirect_url' => '/welcome'], [], '/login?{cHash:id=4&redirect_url=/public}'),
                self::signIn('member', ['return_url' => '/public', 'redirect_url' => '/welcome']),
            );
            yield 'referrer of the request' => $scenario(
                ['redirectMode' => 'referer'],
                self::form(['server' => ['HTTP_REFERER' => 'http://website.local/public?a=1']]),
                self::form(['server' => ['HTTP_REFERER' => 'http://evil.example/']]),
                self::linked('referer=/welcome', ['server' => ['HTTP_REFERER' => 'http://website.local/public']]),
                self::signIn('member', ['redirectReferrer' => 'off', 'referer' => '/public']),
                self::form(),
            );
            yield 'referrer switched off for a login' => $scenario(
                ['redirectMode' => 'referer'],
                self::signIn('member', [self::NAMESPACE => ['redirectReferrer' => 'off'], 'referer' => '/public']),
            );
            // A forward to the overview loses the option, only the overview itself respects it.
            $overview = static fn(array $parameters, string $referrer): array => [
                'method' => 'POST',
                'body' => ['referer' => $referrer] + self::LOGIN,
            ] + self::plugin(['action' => 'overview'] + $parameters);
            foreach (['referer', 'refererDomains'] as $mode) {
                foreach (['off', 'other', ''] as $option) {
                    yield 'login on the overview with ' . $mode . ' and the option "' . $option . '"' => $scenario(
                        ['redirectMode' => $mode, 'domains' => 'website.local'],
                        $overview($option === '' ? [] : ['redirectReferrer' => $option], 'http://website.local/public'),
                    );
                }
            }
            yield 'referrer option as array' => $scenario(
                ['redirectMode' => 'referer'],
                self::plugin(['redirectReferrer' => ['off']]),
                self::signIn('member', [self::NAMESPACE => ['redirectReferrer' => ['off']], 'referer' => '/public']),
            );
            yield 'referrer without the mode' => $scenario(
                ['redirectMode' => 'login'],
                self::form(['server' => ['HTTP_REFERER' => 'http://website.local/public']]),
                self::signIn('member', ['referer' => '/public']),
            );
            $referrers = ['http://website.local/public?logintype=logout', 'http://second.local/sub/', 'https://second.local/', 'http://evil.example/', '/public', 'http://website.local'];
            foreach (['', 'website.local', 'local', 'cond.local', 'second.local, website.local', 'evil.example', 'secondXlocal', '.*'] as $domains) {
                foreach ($referrers as $referrer) {
                    yield 'referrer ' . $referrer . ' with domains "' . $domains . '"' => $scenario(
                        ['redirectMode' => 'refererDomains', 'domains' => $domains],
                        self::signIn('member', ['referer' => $referrer]),
                    );
                }
            }
            yield 'referrer with domains switched off for a login' => $scenario(
                ['redirectMode' => 'refererDomains', 'domains' => 'website.local'],
                self::form(['server' => ['HTTP_REFERER' => 'http://website.local/public']]),
                self::signIn('member', [self::NAMESPACE => ['redirectReferrer' => 'off'], 'referer' => 'http://website.local/public']),
            );
        }

        private static function recoveryScenarios(): \Generator
        {
            $users = [
                'member', 'mia@example.com', 'nobody', 'nobody@example.com', 'nomail', 'disabled', 'dora@example.com', 'deleted', 'expired', 'future', 'child', 'elsewhere', 'else@example.com',
                'invalidmail', 'not an email', 'names', 'premium', 'twins@example.com', 'MEMBER', ' member ', '', '0', ' ',
            ];
            foreach ($users as $user) {
                yield 'recovery for "' . $user . '"' => [[self::recoveryForm(), self::recover($user), self::form(), self::form()]];
            }
            yield 'recovery for an array' => [[self::recoveryForm(), self::recover(['member'])]];
            yield 'recovery with a link' => [[self::plugin(['action' => 'recovery', 'controller' => 'PasswordRecovery', 'userIdentifier' => 'member'])]];
            yield 'recovery without form' => [[self::submit('recovery', ['userIdentifier' => 'member', '__trustedProperties' => '', '__referrer' => ''])]];
            yield 'recovery with changed trusted properties' => [[self::recoveryForm(), self::submit('recovery', ['userIdentifier' => 'member', '__trustedProperties' => 'x'])]];
            yield 'recovery for a username that a user without mail has, too' => [
                [self::recoveryForm(), self::recover('nomail')],
                [],
                [],
                ["UPDATE fe_users SET username = 'nomail' WHERE uid = 12"],
            ];
            yield 'recovery with recursive storage pages' => [
                [self::recoveryForm(), self::recover('child'), self::recover('elsewhere')],
                [],
                self::settings(['recursive' => 1]),
            ];
            yield 'recovery without storage pages' => [[self::recoveryForm(), self::recover('elsewhere')], [], self::settings(['pages' => ''])];
            yield 'recovery without the check of storage pages' => [
                [self::recoveryForm(), self::recover('elsewhere')],
                ['FE' => ['checkFeUserPid' => false]],
            ];
            yield 'recovery in German' => [[
                self::plugin(['action' => 'recovery', 'controller' => 'PasswordRecovery'], [], '/de/anmelden'),
                self::submit('recovery', ['userIdentifier' => 'member'], [], '/de/anmelden'),
                self::get_('/de/anmelden'),
                self::mailed(),
            ]];
            yield 'recovery during a session' => [[self::form(), self::signIn(), self::recoveryForm(), self::recover('member'), self::form()]];
            $limit = [self::recoveryForm()];
            foreach (['member', 'mia@example.com', 'member', 'nobody', 'member', 'member'] as $user) {
                $limit[] = self::recover($user);
            }
            yield 'recovery rate limit' => [[
                ...$limit,
                self::recover('member'),
                self::recover('member', ['browser' => 'other', 'server' => ['REMOTE_ADDR' => '10.0.0.1']]),
                self::recover('premium'),
                self::recover('member', ['time' => 1000]),
                self::recover('member', ['time' => 1900]),
            ]];
            yield 'latest of two mails' => [[
                self::recoveryForm(),
                self::recover('member'),
                self::plugin(['action' => 'showChangePassword', 'controller' => 'PasswordRecovery', 'hash' => '9999999999|x']),
                self::recover('member'),
                self::mailed(),
            ]];
        }

        private static function mailScenarios(): \Generator
        {
            $recovery = [self::recoveryForm(), self::recover('names')];
            $mail = static fn(array $mail, array $settings = [], array $configuration = []): array => [$recovery, ['MAIL' => $mail] + $configuration, self::settings($settings)];
            yield 'mail with a sender of the settings' => $mail([], ['email_from' => 'shop@example.com', 'email_fromName' => 'Shöp, Inc. (x)']);
            yield 'mail with a long sender' => $mail([], ['email_from' => 'shop@example.com', 'email_fromName' => 'Ünser sehr langer Name für den Äbsender der nicht in eine Zeile paßt und "Zeichen" hat']);
            yield 'mail with an address to reply to' => $mail(['defaultMailReplyToAddress' => 'reply@example.com', 'defaultMailReplyToName' => 'Reply \\ "here"']);
            yield 'mail with an address to reply to without name' => $mail(['defaultMailReplyToAddress' => 'reply@example.com']);
            foreach (['html', 'plain', 'both'] as $format) {
                yield 'mail with own templates, ' . $format => $mail(
                    ['format' => $format],
                    ['email.templateRootPaths.30' => 'EXT:rust_oracle_felogin/Resources/Private/Email/', 'email.templateName' => 'Custom', 'dateFormat' => 'd.m.Y \a\t H:i:s (D, N W t L)'],
                );
            }
            yield 'mail with an unknown format' => $mail(['format' => 'other']);
            yield 'mail with an unknown template' => $mail([], ['email.templateName' => 'Missing']);
            yield 'mail with the colors of the backend' => $mail([], [], ['EXTENSIONS' => ['backend' => ['loginHighlightColor' => '#123456']]]);
            yield 'mail with the logo of the backend' => $mail([], [], ['EXTENSIONS' => ['backend' => ['loginLogo' => 'EXT:core/Resources/Public/Images/typo3_black.svg']]]);
            yield 'mail without a site name' => $mail([], [], ['SYS' => ['sitename' => '']]);
            foreach (['1', '0', '-1', 'x', '100'] as $hours) {
                yield 'mail with a link for ' . $hours . ' hours' => [[...$recovery, self::mailed()], [], self::settings(['forgotLinkHashValidTime' => $hours])];
            }
            yield 'mail over https' => [[
                self::plugin(['action' => 'recovery', 'controller' => 'PasswordRecovery'], [], 'https://website.local/login'),
                self::submit('recovery', ['userIdentifier' => 'member'], [], 'https://website.local/login'),
            ]];
            yield 'mail to nowhere' => $mail(['transport' => 'null']);
            yield 'recovery without a sender' => $mail(['defaultMailFromAddress' => '']);
            yield 'recovery without a name of the sender' => $mail(['defaultMailFromName' => '']);
            yield 'recovery without a template' => $mail([], ['email.templateName' => '']);
            yield 'login page without a sender' => [[self::form()], ['MAIL' => ['defaultMailFromAddress' => '']], self::settings(['showForgotPassword' => 1])];
        }

        private static function hashScenarios(): \Generator
        {
            $random = substr(self::HASH, 11);
            $provided = [self::provide()];
            $hashes = [
                'valid' => self::HASH,
                'expired' => self::EXPIRED_HASH,
                'with a changed character' => substr(self::HASH, 0, -1) . '0',
                'with a longer lifetime' => '9999999998|' . $random,
                'without separator' => '9999999999',
                'with a separator too early' => '999999999|' . $random,
                'with a separator too late' => '99999999999|' . $random,
                'without lifetime' => '|' . $random,
                'with spaces' => '         1|' . $random,
                'with letters' => 'abcdefghij|' . $random,
                'signed itself' => self::signature(self::HASH),
                'empty' => '',
                'zero' => '0',
                'as array' => [self::HASH],
            ];
            foreach ($hashes as $name => $hash) {
                yield 'change form with a hash ' . $name => [[self::changeForm($hash)], [], [], $provided];
                yield 'password change with a hash ' . $name => [
                    [self::changeForm(), self::change('Valid-Pass1', null, ['hash' => $hash]), self::form(), self::signIn('member', ['pass' => 'Valid-Pass1'])],
                    [],
                    [],
                    $provided,
                ];
            }
            yield 'change form without a hash' => [[self::plugin(['action' => 'showChangePassword', 'controller' => 'PasswordRecovery'])], [], [], $provided];
            // Only the time decides, the user has the hash.
            yield 'expired hash the user has' => [
                [self::changeForm(self::EXPIRED_HASH), self::form(), self::submit('changePassword', ['newPass' => 'Valid-Pass1', 'newPassRepeat' => 'Valid-Pass1', 'hash' => self::EXPIRED_HASH]), self::form(), self::signIn('member', ['pass' => 'Valid-Pass1'])],
                [],
                [],
                [self::provide(self::EXPIRED_HASH)],
            ];
            yield 'hash stored without signature' => [
                [self::changeForm()],
                [],
                [],
                ["UPDATE fe_users SET felogin_forgotHash = '" . self::HASH . "' WHERE uid = 1"],
            ];
            yield 'hash signed for another purpose' => [
                [self::changeForm()],
                [],
                [],
                ["UPDATE fe_users SET felogin_forgotHash = '" . hash_hmac('sha3-256', self::HASH, self::KEY . RecoveryConfiguration::class) . "' WHERE uid = 1"],
            ];
            yield 'hash without a user' => [[self::changeForm()]];
            foreach (['disabled' => 4, 'expired' => 5, 'future' => 6, 'deleted' => 7, 'elsewhere' => 14] as $name => $user) {
                yield 'hash of the user ' . $name => [
                    [self::changeForm(), self::submit('changePassword', ['newPass' => 'Valid-Pass1', 'newPassRepeat' => 'Valid-Pass1', 'hash' => self::HASH])],
                    [],
                    [],
                    [self::provide(self::HASH, $user)],
                ];
            }
            yield 'link of the mail before and after its end' => [
                [self::recoveryForm(), self::recover('member'), self::mailed(['time' => 3500]), self::mailed(['time' => 3700])],
                [],
                self::settings(['forgotLinkHashValidTime' => 1]),
            ];
            yield 'change form with a wrong cHash' => [
                [self::get_('/login?' . http_build_query([self::NAMESPACE => ['action' => 'showChangePassword', 'controller' => 'PasswordRecovery', 'hash' => self::HASH]]) . '&cHash=1234')],
                [],
                [],
                $provided,
            ];
        }

        private static function passwordScenarios(): \Generator
        {
            $provided = [self::provide()];
            $change = static fn(array $steps, array $configuration = []): array => [[self::changeForm(), ...$steps], $configuration, [], $provided];
            $passwords = [
                'too short' => ['Ab1-'],
                'against all rules' => [''],
                'of zeros' => ['0'],
                'without upper case' => ['valid-pass1'],
                'without lower case' => ['VALID-PASS1'],
                'without digit' => ['Valid-Pass'],
                'without special character' => ['ValidPass1'],
                'of umlauts' => ['äöüÄÖÜß'],
                'like the current one' => ['password'],
                'with spaces' => [' Valid Pass1 '],
                'and another one' => ['Valid-Pass1', 'Valid-Pass2'],
                'too short and another one' => ['a', 'b'],
                'without repetition' => ['Valid-Pass1', ''],
                'only repeated' => ['', 'Valid-Pass1'],
                'as array' => [['Valid-Pass1'], ['Valid-Pass1']],
                'with an array as repetition' => ['Valid-Pass1', ['Valid-Pass1']],
            ];
            foreach ($passwords as $name => $password) {
                yield 'new password ' . $name => $change([self::change(...$password)]);
            }
            foreach (['newPass', 'newPassRepeat', 'hash'] as $missing) {
                yield 'password change without ' . $missing => $change([
                    self::submit('changePassword', array_diff_key(['newPass' => 'Valid-Pass1', 'newPassRepeat' => 'Valid-Pass1', 'hash' => self::HASH], [$missing => 1])),
                ]);
            }
            yield 'password change with a link' => [
                [self::plugin(['action' => 'changePassword', 'controller' => 'PasswordRecovery', 'newPass' => 'Valid-Pass1', 'newPassRepeat' => 'Valid-Pass1', 'hash' => self::HASH])],
                [],
                [],
                $provided,
            ];
            yield 'new password in German' => [
                [
                    self::plugin(['action' => 'showChangePassword', 'controller' => 'PasswordRecovery', 'hash' => self::HASH], [], '/de/anmelden'),
                    self::submit('changePassword', ['newPass' => 'a', 'newPassRepeat' => 'b', 'hash' => self::HASH], [], '/de/anmelden'),
                    self::submit('changePassword', ['newPass' => 'Valid-Pass1', 'newPassRepeat' => 'Valid-Pass1', 'hash' => self::HASH], [], '/de/anmelden'),
                    self::get_('/de/anmelden'),
                ],
                [],
                [],
                $provided,
            ];
            // The random hash of the mail, from the form to the login with the new password.
            yield 'recovery of a password' => [
                [
                    self::form(),
                    self::signIn('member', ['pass' => 'forgotten']),
                    self::recoveryForm(),
                    self::recover('member'),
                    self::form(),
                    self::mailed(),
                    self::change('short'),
                    self::change('Valid-Pass1'),
                    self::plugin(['action' => 'login', 'controller' => 'Login', 'redirectReferrer' => 'off'], ['server' => ['HTTP_REFERER' => 'http://website.local/public']]),
                    self::signIn(),
                    self::signIn('member', ['pass' => 'Valid-Pass1']),
                    self::mailed(),
                    self::change('Valid-Pass2'),
                ],
                [],
                self::settings(['showForgotPassword' => 1, 'redirectMode' => 'referer']),
            ];
            yield 'sessions after a password change' => $change([
                self::form(['browser' => 'first']),
                self::signIn('member', [], ['browser' => 'first']),
                self::form(['browser' => 'second']),
                self::signIn('member', [], ['browser' => 'second']),
                self::form(['browser' => 'premium']),
                self::signIn('premium', [], ['browser' => 'premium']),
                self::changeForm(self::HASH, ['browser' => 'first']),
                self::change('Valid-Pass1', null, [], ['browser' => 'first']),
                self::get_('/members', ['browser' => 'first']),
                self::get_('/members', ['browser' => 'second']),
                self::get_('/members', ['browser' => 'premium']),
            ]);
            $policy = static fn(string $name, array $validators): array => ['FE' => ['passwordPolicy' => $name], 'SYS' => ['passwordPolicies' => ['oracle' => ['validators' => $validators]]]];
            $core = \TYPO3\CMS\Core\PasswordPolicy\Validator\CorePasswordValidator::class;
            $current = \TYPO3\CMS\Core\PasswordPolicy\Validator\NotCurrentPasswordValidator::class;
            $steps = [self::change('a'), self::change('password')];
            yield 'password policy with own options' => $change($steps, $policy('oracle', [$core => ['options' => ['minimumLength' => 2]]]));
            yield 'password policy without options' => $change($steps, $policy('oracle', [$current => [], $core => []]));
            yield 'password policy with excluded actions' => $change($steps, $policy('oracle', [
                $core => ['options' => [], 'excludeActions' => [\TYPO3\CMS\Core\PasswordPolicy\PasswordPolicyAction::UPDATE_USER_PASSWORD]],
                $current => ['options' => [], 'excludeActions' => [\TYPO3\CMS\Core\PasswordPolicy\PasswordPolicyAction::NEW_USER_PASSWORD]],
            ]));
            yield 'password policy without validators' => $change($steps, $policy('oracle', []));
            yield 'password policy that is unknown' => $change($steps, $policy('unknown', []));
            yield 'no password policy' => $change($steps, $policy('', []));
        }

        private static function eventScenarios(): \Generator
        {
            foreach (['record', 'modify', 'cancel'] as $mode) {
                $configuration = ['EXTCONF' => ['rust_oracle_felogin' => $mode]];
                $settings = self::settings(['redirectMode' => 'login,logout,getpost', 'redirectPageLogin' => 5, 'redirectPageLogout' => 6]);
                yield 'events (' . $mode . ') of a login' => [
                    [self::form(), self::signIn('member', ['pass' => 'wrong']), self::signIn(), self::plugin(['action' => 'overview']), self::form(), self::signOut()],
                    $configuration,
                    $settings,
                ];
                yield 'events (' . $mode . ') of a login without redirect' => [
                    [self::form(), self::signIn(), self::signOut()],
                    $configuration,
                ];
                yield 'events (' . $mode . ') of addresses' => [
                    [
                        self::form(),
                        self::linked('redirect_url=/public'),
                        self::linked('redirect_url=https://allowed.example/'),
                        self::linked('redirect_url=https://evil.example/'),
                        self::signIn('member', ['redirect_url' => 'https://allowed.example/']),
                    ],
                    $configuration,
                    self::settings(['redirectMode' => 'getpost']),
                ];
                yield 'events (' . $mode . ') of a recovery' => [
                    [self::recoveryForm(), self::recover('member'), self::recover('nobody'), self::mailed(), self::change('a'), self::change('Valid-Pass1')],
                    $configuration,
                ];
            }
        }

        /**
         * The login page is the error page of pages for members, or what their error handler leads to.
         */
        private static function errorPageScenarios(): \Generator
        {
            $sites = static fn(array $handler): array => [
                'oracle' => [
                    ['rootPageId' => 1, 'base' => 'http://website.local/'],
                    [
                        ['languageId' => 0, 'title' => 'English', 'navigationTitle' => '', 'base' => '/', 'locale' => 'en_US.UTF8', 'flag' => 'global'],
                        ['languageId' => 1, 'title' => 'Deutsch', 'navigationTitle' => '', 'base' => '/de/', 'locale' => 'de_DE.UTF8', 'flag' => 'global', 'fallbackType' => 'fallback', 'fallbacks' => '0'],
                    ],
                    [['errorCode' => 403] + $handler],
                ],
            ];
            $page = $sites(['errorHandler' => 'Page', 'errorContentSource' => 't3://page?uid=4']);
            foreach (['referer', 'refererDomains', 'getpost', ''] as $mode) {
                $settings = self::settings(['redirectMode' => $mode, 'domains' => 'website.local']);
                yield 'login on the error page, redirect mode "' . $mode . '"' => [[
                    self::get_('/members'),
                    self::signIn(path: '/members', body: ['referer' => '{field:referer}']),
                    self::get_('/members'),
                    self::signOut([], [], '/members'),
                ], [], $settings, [], $page];
            }
            $settings = self::settings(['redirectMode' => 'referer']);
            yield 'login with the address of the form on the error page' => [[
                self::get_('/members', ['server' => ['HTTP_REFERER' => 'http://website.local/public']]),
                ['url' => 'http://website.local{action}'] + self::signIn(path: '/login', body: ['referer' => '{field:referer}']),
            ], [], $settings, [], $page];
            yield 'login refused on the error page' => [[
                self::get_('/members'),
                self::signIn(path: '/members', body: ['pass' => 'wrong', 'referer' => '{field:referer}']),
                self::get_('/premium'),
            ], [], $settings, [], $page];
            yield 'addresses of requests in the form on the error page' => [[
                self::get_('/members?{cHash:id=3&foo=%22%3E%3Cb%3E}'),
                self::get_('/members?referer=//evil.example/'),
                self::get_('/members?{cHash:id=3&referer=//evil.example/}'),
                self::get_('/members?{cHash:id=3&tx_felogin_login[redirectReferrer]=off}'),
                self::post(['referer' => 'https://evil.example/'], [], '/members'),
                self::get_('/de/members'),
            ], [], $settings, [], $page];
            $redirect = ['errorHandler' => 'LoginRedirect', 'loginRedirectTarget' => 't3://page?uid=4'];
            foreach (['return_url', 'redirect_url'] as $parameter) {
                yield 'login after a redirect with ' . $parameter => [[
                    self::get_('/members'),
                    self::linked($parameter . '=http://website.local/members'),
                    self::signIn('member', [$parameter => '{field:redirect_url}']),
                ], [], self::settings(['redirectMode' => 'getpost']), [], $sites($redirect + ['loginRedirectParameter' => $parameter])];
            }
        }

        private static function secondSiteScenarios(): \Generator
        {
            $options = ['server' => ['SCRIPT_NAME' => '/sub/index.php']];
            $path = 'http://second.local/sub/login';
            yield 'site set with settings' => [[
                self::get_($path, $options),
                self::signIn('child', ['redirect_url' => '/sub/'], $options, $path),
                self::get_($path, $options),
                self::plugin(['action' => 'recovery', 'controller' => 'PasswordRecovery'], $options, $path, 51),
                self::submit('recovery', ['userIdentifier' => 'names'], $options, $path, 51),
            ]];
        }
    }
}
