<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Frontend;

use PHPUnit\Framework\Attributes\DataProvider;
use PHPUnit\Framework\Attributes\Test;
use Psr\Http\Message\ResponseInterface;
use Psr\Http\Message\ServerRequestInterface;
use TYPO3\CMS\Core\Authentication\BackendUserAuthentication;
use TYPO3\CMS\Core\Cache\CacheManager;
use TYPO3\CMS\Core\Context\Context;
use TYPO3\CMS\Core\Context\UserAspect;
use TYPO3\CMS\Core\Core\Bootstrap;
use TYPO3\CMS\Core\Core\ClassLoadingInformation;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Core\RequestId;
use TYPO3\CMS\Core\Crypto\PasswordHashing\Md5PasswordHash;
use TYPO3\CMS\Core\Crypto\PasswordHashing\PasswordHashFactory;
use TYPO3\CMS\Core\Database\Connection;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\DataHandling\DataHandler;
use TYPO3\CMS\Core\Error\Http\StatusException;
use TYPO3\CMS\Core\Http\ImmediateResponseException;
use TYPO3\CMS\Core\Http\ServerRequest;
use TYPO3\CMS\Core\Http\Uri;
use TYPO3\CMS\Core\Localization\LanguageServiceFactory;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\Core\Resource\ResourceFactory;
use TYPO3\CMS\Core\Security\Nonce;
use TYPO3\CMS\Core\Security\RequestToken;
use TYPO3\CMS\Core\Session\UserSessionManager;
use TYPO3\CMS\Core\Tests\Functional\SiteHandling\SiteBasedTestTrait;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\CMS\Frontend\Http\Application;
use TYPO3\CMS\Frontend\Page\CacheHashCalculator;
use TYPO3\TestingFramework\Core\Functional\Framework\FrameworkState;
use TYPO3\TestingFramework\Core\Functional\Framework\Frontend\InternalRequestContext;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

require_once __DIR__ . '/../../schema/oracle/StoredSchema.php';
require_once __DIR__ . '/../../schema/oracle/SqlOfTheSystem.php';
require_once __DIR__ . '/../../schema/oracle/DataSetsOfTheSystem.php';

// The autoloader of the repository does not know the classes of the fixture extension.
require_once __DIR__ . '/Extensions/rust_oracle_login/Classes/ErrorPageServer.php';
require_once __DIR__ . '/Extensions/rust_oracle_login/Classes/PageCacheIdentifier.php';
require_once __DIR__ . '/Extensions/rust_oracle_login/Classes/UserFunctions.php';

/**
 * Records sequences of frontend requests of one or more browsers with the frontend user
 * sessions, users, logs and page cache entries after each of them: login, logout, session
 * handling, access restricted pages and content, and the page cache with its flushing by the
 * DataHandler.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/frontend/oracle/FrontendLoginOracleTest.php
 */
class FrontendLoginOracleTest extends FunctionalTestCase
{
    use \TYPO3\CMS\RustOracle\Schema\DataSetsOfTheSystem;

    use SiteBasedTestTrait;

    protected const LANGUAGE_PRESETS = [
        'EN' => ['id' => 0, 'title' => 'English', 'locale' => 'en_US.UTF8'],
        'DE' => ['id' => 1, 'title' => 'Deutsch', 'locale' => 'de_DE.UTF8'],
    ];

    protected const FIXTURE = 'frontend-login.json';

    /** What stands for a field that is not sent. */
    private const MISSING = "\0missing";

    protected array $testExtensionsToLoad = [
        'crates/frontend/oracle/Extensions/rust_oracle_login',
    ];

    protected array $configurationToUseInTestInstance = [
        'SYS' => [
            'caching' => [
                'cacheConfigurations' => [
                    'pages' => ['backend' => \TYPO3\CMS\Core\Cache\Backend\Typo3DatabaseBackend::class],
                ],
            ],
        ],
    ];

    private const PASSWORD = 'password';

    /** What the last response has to contain. */
    protected string $expected = '';

    private static array $environment = [];
    private static array $scenarios = [];
    private static array $hashes = [];

    protected const LOGIN = [
        'logintype' => 'login',
        'user' => 'member',
        'pass' => self::PASSWORD,
        '__RequestToken' => '{requestToken}',
    ];

    protected static function get_(string $path, array $options = []): array
    {
        return ['method' => 'GET', 'url' => (str_starts_with($path, 'http') ? '' : 'http://website.local') . $path] + $options;
    }

    protected static function post(array $body, array $options = [], string $path = '/'): array
    {
        return ['method' => 'POST', 'body' => $body] + self::get_($path, $options);
    }

    protected static function login(string $user = 'member', array $options = []): array
    {
        return self::post(['user' => $user] + self::LOGIN, $options);
    }

    public static function scenarios(): \Generator
    {
        yield from self::loginScenarios();
        yield from self::sessionScenarios();
        yield from self::cacheScenarios();
        yield from self::flushScenarios();
    }

    private static function loginScenarios(): \Generator
    {
        $home = self::get_('/');
        yield 'anonymous visitor' => [[
            $home,
            self::get_('/members'),
            self::get_('/any-login'),
            self::get_('/hide-at-login'),
            self::get_('/premium'),
            self::get_('/premium/child'),
            self::get_('/two-groups'),
        ]];
        yield 'login and logout of a member' => [[
            $home,
            self::login(),
            $home,
            self::get_('/members'),
            self::get_('/any-login'),
            self::get_('/hide-at-login'),
            self::get_('/premium'),
            self::get_('/premium/child'),
            self::get_('/two-groups'),
            self::get_('/shortcut'),
            self::post(['logintype' => 'logout']),
            self::get_('/members'),
            $home,
        ]];
        yield 'login of a user with a subgroup' => [[
            $home,
            self::login('premium'),
            self::get_('/members'),
            self::get_('/premium/child'),
            $home,
        ]];
        yield 'login of a user without groups' => [[
            $home,
            self::login('nogroup'),
            self::get_('/any-login'),
            self::get_('/hide-at-login'),
        ]];
        yield 'login of a user with hidden, deleted and unknown groups' => [[
            $home,
            self::login('hiddengroup'),
            self::get_('/any-login'),
        ]];
        yield 'login of a user with many groups' => [[$home, self::login('many'), $home]];
        yield 'login on another page' => [[
            $home,
            self::post(self::LOGIN, [], '/public'),
            self::post(['logintype' => 'logout'], [], '/members'),
        ]];
        yield 'login on a restricted page' => [[$home, self::post(self::LOGIN, [], '/members')]];
        yield 'logout with a link' => [[$home, self::login(), self::get_('/?logintype=logout'), $home]];
        yield 'logout without a session' => [[self::post(['logintype' => 'logout'])]];
        yield 'login with whitespace around the username' => [[$home, self::login(' member ')]];
        yield 'login with the username in another case' => [[$home, self::login('MEMBER')]];
        yield 'login over https' => [[
            self::get_('https://website.local/'),
            self::post(self::LOGIN, [], 'https://website.local/'),
            self::get_('https://website.local/members'),
            self::post(['logintype' => 'logout'], [], 'https://website.local/'),
        ]];

        foreach (['disabled', 'expired', 'future', 'deleted', 'stored', 'nobody', '', '0'] as $user) {
            yield 'login refused: user "' . $user . '"' => [[$home, self::login($user), $home]];
        }
        yield 'login refused: wrong password' => [[$home, self::post(['pass' => 'wrong'] + self::LOGIN), $home]];
        yield 'login refused: empty password' => [[$home, self::post(['pass' => ''] + self::LOGIN), $home]];
        yield 'login refused: password with whitespace only' => [[$home, self::post(['pass' => '  '] + self::LOGIN)]];
        yield 'login refused: arrays as credentials' => [[
            $home,
            self::post(['user' => ['member'], 'pass' => ['password']] + self::LOGIN),
        ]];
        yield 'login refused: missing request token' => [[
            $home,
            self::post(['__RequestToken' => ''] + self::LOGIN),
            self::get_('/members'),
        ]];
        yield 'login refused: invalid request token' => [[
            $home,
            self::post(['__RequestToken' => 'invalid'] + self::LOGIN),
            self::post(['__RequestToken' => '{requestToken}x'] + self::LOGIN),
            self::get_('/members'),
        ]];
        yield 'login refused: request token as array' => [[$home, self::post(['__RequestToken' => ['{requestToken}']] + self::LOGIN)]];
        yield 'login refused: request token of the backend' => [
            [$home, self::login()],
            [],
            ['page.40.scope = core/user-auth/be'],
        ];
        yield 'login refused: request token without nonce cookie' => [[
            $home,
            self::login('member', ['cookies' => []]),
        ]];
        yield 'login refused: request token of another nonce' => [[
            $home,
            self::get_('/', ['browser' => 'other']),
            self::login('member', ['cookies' => []]),
            self::post(['__RequestToken' => '{requestToken:0}'] + self::LOGIN, ['browser' => 'other']),
        ]];
        yield 'login refused: expired nonce' => [[
            self::post(['__RequestToken' => '{forgedToken:-901}'] + self::LOGIN),
            self::post(['__RequestToken' => '{forgedToken:-800}'] + self::LOGIN),
        ]];
        yield 'login refused: request token used twice' => [[
            $home,
            self::login(),
            self::post(['logintype' => 'logout']),
            self::post(['__RequestToken' => '{requestToken:0}'] + self::LOGIN),
        ]];
        yield 'login refused: credentials in the URL' => [[
            $home,
            self::get_('/?logintype=login&user=member&pass=password'),
        ], ['FE' => ['cacheHash' => ['excludedParameters' => ['logintype', 'user', 'pass']]]]];
        yield 'login with the request token as header' => [[
            $home,
            self::post(['__RequestToken' => ''] + self::LOGIN, ['headers' => ['X-TYPO3-RequestToken' => '{requestToken}']]),
        ]];
        yield 'many open login forms' => [[$home, $home, $home, $home, $home, $home, $home, self::login()]];

        yield 'login without storage page check' => [
            [$home, self::login('stored')],
            ['FE' => ['checkFeUserPid' => false]],
        ];
        yield 'login with an outdated password hash' => [[$home, self::login('hashed'), self::get_('/members')]];
        yield 'login with an unknown password hash' => [
            [$home, self::login('hashed')],
            [],
            [],
            ["UPDATE fe_users SET password = 'password' WHERE uid = 12"],
        ];
        yield 'login rate limit' => [[
            $home,
            self::post(['pass' => 'wrong1'] + self::LOGIN),
            self::post(['pass' => 'wrong2'] + self::LOGIN),
            self::login(),
            $home,
            self::login('member', ['server' => ['REMOTE_ADDR' => '10.0.0.1']]),
        ], ['FE' => ['loginRateLimit' => 2]]];
        yield 'login rate limit reset by a login' => [[
            $home,
            self::post(['pass' => 'wrong1'] + self::LOGIN),
            self::login(),
            self::post(['logintype' => 'logout']),
            self::post(['pass' => 'wrong2'] + self::LOGIN),
            self::login(),
        ], ['FE' => ['loginRateLimit' => 2]]];
        yield 'login rate limit with excluded address' => [[
            $home,
            self::post(['pass' => 'wrong1'] + self::LOGIN),
            self::post(['pass' => 'wrong2'] + self::LOGIN),
            self::login(),
        ], ['FE' => ['loginRateLimit' => 1, 'loginRateLimitIpExcludeList' => '127.0.0.*']]];
    }

    private static function sessionScenarios(): \Generator
    {
        $home = self::get_('/');
        yield 'timed out session' => [[
            $home,
            self::login(),
            self::get_('/members', ['ageSessions' => 6100]),
            self::get_('/members'),
        ]];
        yield 'session timestamp update' => [[
            $home,
            self::login(),
            self::get_('/members', ['ageSessions' => 120]),
            self::get_('/members', ['ageSessions' => 5000]),
            self::get_('/members', ['ageSessions' => 5000]),
        ]];
        yield 'session check without update' => [[
            $home,
            self::login(),
            self::get_('/members?skipSessionUpdate=1', ['ageSessions' => 120]),
        ], ['FE' => ['cacheHash' => ['excludedParameters' => ['skipSessionUpdate']]]]];
        yield 'session timeout zero' => [
            [$home, self::login(), self::get_('/members')],
            ['FE' => ['sessionTimeout' => 0]],
        ];
        yield 'online timestamp' => [[
            $home,
            self::login(),
            self::get_('/members', ['sql' => ['UPDATE fe_users SET is_online = 5']]),
            self::get_('/members', ['ageSessions' => 30]),
            self::get_('/members', ['ageSessions' => 61]),
        ]];
        foreach ([
            'disabled' => 'UPDATE fe_users SET disable = 1 WHERE uid = 1',
            'deleted' => 'UPDATE fe_users SET deleted = 1 WHERE uid = 1',
            'expired' => 'UPDATE fe_users SET endtime = 1000000000 WHERE uid = 1',
            'removed' => 'DELETE FROM fe_users WHERE uid = 1',
            'moved' => 'UPDATE fe_users SET pid = 20 WHERE uid = 1',
            'without groups' => "UPDATE fe_users SET usergroup = '' WHERE uid = 1",
            'group hidden' => 'UPDATE fe_groups SET hidden = 1 WHERE uid = 1',
        ] as $name => $statement) {
            yield 'user changed during the session: ' . $name => [[
                $home,
                self::login(),
                self::get_('/members', ['sql' => [$statement]]),
                $home,
                self::login('member2'),
            ]];
        }
        yield 'login as another user during a session' => [[$home, self::login(), self::login('premium'), $home]];
        yield 'wrong login during a session' => [[
            $home,
            self::login(),
            self::post(['pass' => 'wrong'] + self::LOGIN),
            self::get_('/members'),
        ]];
        yield 'invalid session cookies' => [[
            $home,
            self::login(),
            self::get_('/members', ['cookies' => ['fe_typo_user' => 'invalid']]),
            self::get_('/members', ['cookies' => ['fe_typo_user' => '{cookie:fe_typo_user}x']]),
            self::get_('/members', ['cookies' => ['fe_typo_user' => '']]),
            self::get_('/members', ['cookies' => []]),
            self::get_('/members'),
        ]];
        yield 'session cookie after logout' => [[
            $home,
            self::login(),
            self::post(['logintype' => 'logout']),
            self::get_('/members', ['cookies' => ['fe_typo_user' => '{cookie:fe_typo_user}']]),
        ]];
        yield 'ip locked session' => [[
            $home,
            self::login(),
            self::get_('/members', ['server' => ['REMOTE_ADDR' => '10.0.0.1']]),
            self::get_('/members', ['server' => ['REMOTE_ADDR' => '127.0.0.9']]),
        ], ['FE' => ['lockIP' => 3]]];
        yield 'cookie settings' => [[
            $home,
            self::login(),
            self::get_('/members'),
            self::post(['logintype' => 'logout']),
        ], [
            'SYS' => ['cookieDomain' => 'other.local'],
            'FE' => ['cookieDomain' => '.website.local', 'cookieName' => 'oracle_user', 'cookieSameSite' => 'none'],
        ]];

        $permanent = static fn(string $value): array => self::post(['permalogin' => $value] + self::LOGIN);
        $lifetime = static fn(int $permalogin): array => ['FE' => ['lifetime' => 86400, 'permalogin' => $permalogin]];
        yield 'permanent login' => [[
            $home,
            $permanent('1'),
            self::get_('/members', ['ageSessions' => 7000]),
            self::post(['logintype' => 'logout']),
        ], $lifetime(0)];
        yield 'permanent login not requested' => [[$home, self::login(), self::get_('/members')], $lifetime(0)];
        yield 'permanent login by default' => [[$home, self::login(), self::get_('/members')], $lifetime(1)];
        yield 'permanent login declined' => [[$home, $permanent('0'), self::get_('/members')], $lifetime(1)];
        yield 'permanent login enforced' => [[$home, $permanent('0'), self::get_('/members')], $lifetime(2)];
        yield 'permanent login disabled' => [[$home, $permanent('1'), self::get_('/members')], $lifetime(-1)];
        yield 'permanent login without lifetime' => [[$home, $permanent('1'), self::get_('/members')]];

        $data = static fn(array $body): array => self::post($body);
        yield 'session data of an anonymous visitor' => [[
            $data(['ses' => ['oracle' => 'first', 'other' => ['a' => 'b']]]),
            $home,
            $data(['ses' => ['oracle' => 'condition']]),
            $home,
            $home + ['browser' => 'other'],
            $data(['ses' => ['oracle' => '', 'other' => '']]),
            $home,
        ]];
        yield 'session data survives the login' => [[
            $data(['ses' => ['oracle' => 'cart'], 'user' => ['oracle' => 'ignored']]),
            self::login(),
            $home,
            $data(['ses' => ['oracle' => 'more']]),
            self::post(['logintype' => 'logout']),
            $home,
        ]];
        yield 'session data survives a failed login' => [[
            $data(['ses' => ['oracle' => 'cart']]),
            self::post(['pass' => 'wrong'] + self::LOGIN),
            $home,
        ]];
        yield 'session data of a user' => [[
            $home,
            self::login(),
            $data(['ses' => ['oracle' => 'session'], 'user' => ['oracle' => 'profile']]),
            $data(['ses' => ['oracle' => '']]),
            self::post(['logintype' => 'logout']),
            self::login(),
            $data(['user' => ['oracle' => '']]),
        ]];
        yield 'permanent anonymous session' => [
            [$data(['ses' => ['oracle' => 'first'], 'permalogin' => '1']), $home],
            $lifetime(0),
        ];
        yield 'session data on a page without access' => [[
            self::post(['ses' => ['oracle' => 'first']], [], '/members'),
            $home,
        ]];
    }

    private static function cacheScenarios(): \Generator
    {
        $home = self::get_('/');
        $public = self::get_('/public');
        $later = static fn(array $request, int $seconds): array => $request + ['time' => $seconds];
        yield 'cached page' => [[$home, $later($home, 10), $later($home, 86400 * 364), $later($home, 86400 * 366)]];
        yield 'cached pages of visitors, members and other groups' => [[
            $home,
            self::login('member', ['time' => 1]),
            $later($home, 2),
            $later($home, 3) + ['browser' => 'anonymous'],
            $home + ['browser' => 'premium', 'time' => 4],
            self::login('premium', ['browser' => 'premium', 'time' => 5]),
            $home + ['browser' => 'premium', 'time' => 6],
            $home + ['browser' => 'second', 'time' => 7],
            self::login('member2', ['browser' => 'second', 'time' => 8]),
            self::get_('/members', ['time' => 9]),
            self::get_('/members', ['browser' => 'second', 'time' => 10]),
            self::get_('/members', ['browser' => 'premium', 'time' => 11]),
            self::get_('/members', ['browser' => 'anonymous', 'time' => 12]),
            self::post(['logintype' => 'logout'], ['time' => 13]),
            self::get_('/members', ['time' => 14]),
            $later($home, 15),
        ]];
        yield 'cache variants' => [[
            $home,
            self::get_('/?type=98'),
            self::get_('/de/'),
            self::get_('/de/public'),
            $public,
            self::get_('/?id=2'),
            self::get_('/public?utm_source=oracle', ['time' => 5]),
            self::get_('/public?{cHash:id=2&foo=bar}'),
            self::get_('/public?{cHash:id=2&foo=baz}'),
            self::get_('/public?{cHash:id=2&foo=bar}', ['time' => 6]),
            self::get_('/public?foo=bar'),
            self::get_('/public?foo=bar&cHash=1234'),
            self::get_('/?type=77'),
            self::get_('/?type=98', ['time' => 7]),
            self::get_('https://website.local/public', ['time' => 8]),
        ]];
        yield 'cache period' => [
            [$home, $later($home, 59), $later($home, 61), $later($home, 62)],
            [],
            ['config.cache_period = 60'],
        ];
        yield 'cache timeout and tags of the page' => [[
            self::get_('/timeout'),
            self::get_('/timeout', ['time' => 90]),
            self::get_('/timeout', ['time' => 101]),
        ]];
        yield 'cache until midnight' => [[$home], [], ['config.cache_clearAtMidnight = 1']];
        yield 'cache until content starts and ends' => [[
            $public + ['sql' => [
                'UPDATE tt_content SET pid = 2, starttime = {time:600} WHERE uid = 1',
                'UPDATE tt_content SET pid = 2, endtime = {time:300} WHERE uid = 2',
            ]],
            $later($public, 360),
            $later($public, 420),
        ]];
        yield 'cache until records of other pages start' => [
            [$public + ['sql' => ['UPDATE fe_users SET starttime = {time:600} WHERE uid = 8']]],
            [],
            ['config.cache.all = fe_users:20', 'config.cache.2 = tt_content:current, pages:1'],
        ];
        yield 'cache until the page ends' => [[$public + ['sql' => ['UPDATE pages SET endtime = {time:600} WHERE uid = 2']]]];
        yield 'content from another page' => [[self::get_('/content-from')]];
        yield 'cache disabled by TypoScript' => [[$home, $later($home, 5)], [], ['config.no_cache = 1']];
        yield 'cache disabled by parameter' => [[
            self::get_('/public?no_cache=1'),
            $later($public, 5),
            self::get_('/public?no_cache=1', ['time' => 6]),
            $later($public, 7),
            self::post(['no_cache' => '1'], ['time' => 8], '/public'),
        ]];
        yield 'cache with disabled no_cache parameter' => [
            [self::get_('/public?no_cache=1'), $public],
            ['FE' => ['disableNoCacheParameter' => true]],
        ];
        yield 'cache with cHash errors ignored' => [[
            self::get_('/public?foo=bar'),
            self::get_('/public?foo=bar&cHash=1234'),
            $later($public, 5),
        ], ['FE' => ['pageNotFoundOnCHashError' => false]]];
        yield 'cache disabled by a rendering exception' => [[$home, $later($home, 5)], [], [
            'config.contentObjectExceptionHandler = 1',
            'page.90 = USER',
            'page.90.userFunc = TYPO3\CMS\RustOracleLogin\UserFunctions->fail',
        ]];
        yield 'cache tags of content' => [[$home, $later($home, 5)], [], [
            'page.90 = TEXT',
            'page.90.value = tagged',
            'page.90.stdWrap.addPageCacheTags = tag_one, tag_two',
            'page.91 = TEXT',
            'page.91.value = cached',
            'page.91.stdWrap.cache.key = oracle_one',
            'page.91.stdWrap.cache.tags = tag_three',
            'page.91.stdWrap.cache.lifetime = 500',
            'page.92 = TEXT',
            'page.92.value = cached without tags',
            'page.92.stdWrap.cache.key = oracle_two',
            'page.92.stdWrap.cache.lifetime = 400',
        ]];
        yield 'cache tags of content objects' => [[$home], [], [
            'page.90 = COA',
            'page.90.10 = TEXT',
            'page.90.10.value = cached',
            'page.90.cache.key = oracle_three',
            'page.90.cache.tags = tag_four,tag_five',
            'page.91 = TEXT',
            'page.91.value = default lifetime',
            'page.91.cache.key = oracle_four',
            'page.91.cache.lifetime = default',
            'page.92 = TEXT',
            'page.92.value = unlimited lifetime',
            'page.92.cache.key = oracle_five',
            'page.92.cache.lifetime = unlimited',
        ]];
        $cacheable = self::get_('/?type=98');
        foreach ([
            'sendCacheHeaders' => ['config.sendCacheHeaders = 1'],
            'sendCacheHeadersForSharedCaches force' => ['config.sendCacheHeadersForSharedCaches = force', 'config.sendCacheHeaders = 1'],
            'sendCacheHeadersForSharedCaches auto' => ['config.sendCacheHeadersForSharedCaches = auto'],
        ] as $name => $typoScript) {
            yield 'client cache headers: ' . $name => [[
                $cacheable,
                $later($cacheable, 5),
                self::login('member', ['time' => 6]),
                $home,
                self::login('member', ['time' => 7]),
                $later($cacheable, 8),
                $later($cacheable, 9) + ['browser' => 'other'],
                $later($cacheable, 10) + ['browser' => 'other', 'server' => ['REMOTE_ADDR' => '10.0.0.1']],
            ], ['SYS' => ['reverseProxyIP' => '10.0.0.1']], $typoScript];
        }
        yield 'backend user previews a hidden page' => [[
            self::get_('/hidden'),
            self::get_('/hidden', ['browser' => 'backend', 'backendUser' => 1]),
            self::get_('/hidden'),
            $home + ['browser' => 'backend', 'time' => 1],
            $later($home, 2),
            $home + ['browser' => 'backend', 'time' => 3, 'server' => ['HTTP_CACHE_CONTROL' => 'no-cache']],
            $later($home, 4),
            self::get_('/?type=98', ['browser' => 'backend']),
        ], [], ['config.sendCacheHeaders = 1']];
    }

    private static function flushScenarios(): \Generator
    {
        $home = self::get_('/');
        $all = [
            $home,
            self::get_('/public'),
            self::get_('/public/child'),
            self::get_('/timeout'),
            self::get_('/de/public'),
        ];
        $change = static fn(array $data, array $commands = [], array $options = []): array => ['data' => $data, 'commands' => $commands] + $options;
        $content = $change(['tt_content' => [7 => ['header' => 'Changed content']]]);
        $page = $change(['pages' => [14 => ['title' => 'Changed page']]]);
        yield 'flush: content changed' => [[...$all, $content, self::get_('/public', ['time' => 5]), $home + ['time' => 6]]];
        yield 'flush: content created' => [[...$all, $change(['tt_content' => ['NEW1' => ['pid' => 2, 'CType' => 'text', 'header' => 'New']]])]];
        yield 'flush: content deleted' => [[...$all, $change([], ['tt_content' => [7 => ['delete' => 1]]])]];
        yield 'flush: content moved' => [[...$all, $change([], ['tt_content' => [7 => ['move' => 14]]])]];
        yield 'flush: page changed' => [[...$all, $page]];
        yield 'flush: page hidden' => [[...$all, $change(['pages' => [2 => ['hidden' => 1]]]), self::get_('/public')]];
        yield 'flush: page deleted' => [[...$all, $change([], ['pages' => [14 => ['delete' => 1]]]), self::get_('/public/child')]];
        yield 'flush: translated page changed' => [[...$all, $change(['pages' => [10 => ['title' => 'Neuer Titel']]])]];
        $linked = [
            'page.90 = TEXT',
            'page.90.value = Download',
            'page.90.typolink.parameter = t3://file?uid=1',
            'page.91 = FILES',
            'page.91.files = 1',
            'page.91.renderObj = TEXT',
            'page.91.renderObj.data = file:current:title',
        ];
        yield 'flush: file renamed' => [[...$all, ['renameFile' => 'renamed.txt'], $home], [], $linked];
        yield 'flush: file deleted' => [[...$all, ['deleteFile' => true]], [], $linked];
        $manual = str_replace('uid=1', 'uid=2', array_slice($linked, 0, 3));
        yield 'flush: folder renamed' => [[...$all, ['renameFolder' => 'manuals'], $home], [], $manual];
        yield 'flush: folder moved' => [[...$all, ['moveFolder' => '1:/archive/'], $home], [], $manual];
        yield 'flush: file metadata changed' => [
            [...$all, $change(['sys_file_metadata' => [1 => ['title' => 'Changed title']]]), $home],
            [],
            $linked,
        ];
        yield 'flush: file renamed without automatic tags' => [
            [...$all, ['renameFile' => 'renamed.txt']],
            ['SYS' => ['features' => ['frontend.cache.autoTagging' => false]]],
            $linked,
        ];
        yield 'flush: record of a storage folder' => [[...$all, $change(['fe_users' => [8 => ['name' => 'Changed']]])]];
        foreach ([
            'other pages' => "TCEMAIN.clearCacheCmd = 1, 11",
            'pages' => "TCEMAIN.clearCacheCmd = pages",
            'all' => "TCEMAIN.clearCacheCmd = all",
            'tag' => "TCEMAIN.clearCacheCmd = cacheTag:oracle_tag",
            'disabled' => "TCEMAIN.clearCache_disable = 1",
            'grand parent' => "TCEMAIN.clearCache_pageGrandParent = 1",
            'sibling children' => "TCEMAIN.clearCache_pageSiblingChildren = 1",
        ] as $name => $tsConfig) {
            $sql = ["UPDATE pages SET TSconfig = '" . $tsConfig . "' WHERE uid IN (1, 2)"];
            yield 'flush by TSconfig: ' . $name . ', content' => [[...$all, $content], [], [], $sql];
            yield 'flush by TSconfig: ' . $name . ', page' => [[...$all, $page], [], [], $sql];
        }
        yield 'flush by TSconfig: sibling children of the parent' => [
            [...$all, $change(['pages' => [11 => ['title' => 'Changed page']]])],
            [],
            [],
            ["UPDATE pages SET TSconfig = 'TCEMAIN.clearCache_pageSiblingChildren = 1' WHERE uid IN (1, 11)"],
        ];
        foreach (['pages', 'all', '2', 'cacheTag:second_tag', 'cachetag:pageId_1', 'unknown'] as $command) {
            yield 'clear cache command: ' . $command => [[...$all, ['clearCache' => $command, 'backendUserId' => 1]]];
            yield 'clear cache command of an editor: ' . $command => [[...$all, ['clearCache' => $command, 'backendUserId' => 2]]];
        }
        foreach (['pages', 'all'] as $command) {
            yield 'clear cache command allowed for an editor: ' . $command => [
                [...$all, ['clearCache' => $command, 'backendUserId' => 2]],
                [],
                [],
                ["UPDATE be_users SET TSconfig = 'options.clearCache." . $command . " = 1' WHERE uid = 2"],
            ];
        }
        yield 'clear cache command forbidden for an administrator' => [
            [...$all, ['clearCache' => 'all', 'backendUserId' => 1]],
            [],
            [],
            ["UPDATE be_users SET TSconfig = 'options.clearCache.all = 0' WHERE uid = 1"],
        ];
    }

    protected function tearDown(): void
    {
        @unlink($this->additionalConfigurationFile());
        GeneralUtility::rmdir($this->instancePath . '/typo3conf/sites', true);
        parent::tearDown();
    }

    protected function importFixtures(): void
    {
        $this->importCSVDataSet(__DIR__ . '/LoginFixtures/database.csv');
    }

    #[DataProvider('scenarios')]
    #[Test]
    public function record(array $steps, array $configuration = [], array $typoScript = [], array $sql = [], array $sites = [], string $expected = ''): void
    {
        $this->expected = $expected;
        $this->importFixtures();
        $this->writeSiteConfiguration(
            'oracle',
            $this->buildSiteConfiguration(1, 'http://website.local/'),
            [
                $this->buildDefaultLanguageConfiguration('EN', '/'),
                $this->buildLanguageConfiguration('DE', '/de/', ['EN']),
            ],
        );
        $defaultSites = $this->siteFiles();
        foreach ($sites as $identifier => $site) {
            $this->writeSiteConfiguration($identifier, ...$site);
        }
        GeneralUtility::rmdir($this->instancePath . '/fileadmin', true);
        GeneralUtility::mkdir_deep($this->instancePath . '/fileadmin');
        file_put_contents($this->instancePath . '/fileadmin/readme.txt', 'Read me');
        touch($this->instancePath . '/fileadmin/readme.txt', 1733400000);
        GeneralUtility::mkdir_deep($this->instancePath . '/fileadmin/docs');
        GeneralUtility::mkdir_deep($this->instancePath . '/fileadmin/archive');
        file_put_contents($this->instancePath . '/fileadmin/archive/index.html', '');
        file_put_contents($this->instancePath . '/fileadmin/docs/manual.txt', 'Manual');
        touch($this->instancePath . '/fileadmin/docs/manual.txt', 1733400000);
        $this->provideFiles();
        $connection = $this->connection();
        if (self::$hashes === []) {
            self::$hashes = [
                GeneralUtility::makeInstance(PasswordHashFactory::class)->getDefaultHashInstance('FE')->getHashedPassword(self::PASSWORD),
                GeneralUtility::makeInstance(Md5PasswordHash::class)->getHashedPassword(self::PASSWORD),
            ];
        }
        $connection->update('fe_users', ['password' => self::$hashes[0]], ['password' => '']);
        $connection->update('fe_users', ['password' => self::$hashes[1]], ['username' => 'hashed']);
        $database = $this->databaseContents();
        if (self::$environment === []) {
            self::$environment = ['database' => $database, 'sites' => $defaultSites] + $this->environment();
        }
        self::assertSame(self::$environment['database'], $database);
        if ($typoScript !== []) {
            $sql[] = "UPDATE sys_template SET config = config || '\n" . str_replace("'", "''", implode("\n", $typoScript)) . "'";
        }
        $sql = array_map(\TYPO3\CMS\RustOracle\Schema\SqlOfTheSystem::statement(...), $sql);
        foreach ($sql as $statement) {
            $connection->executeStatement($statement);
        }
        if ($configuration !== []) {
            file_put_contents(
                $this->additionalConfigurationFile(),
                "<?php\n\$GLOBALS['TYPO3_CONF_VARS'] = array_replace_recursive(\$GLOBALS['TYPO3_CONF_VARS'], "
                . var_export($configuration, true) . ");\n"
            );
        }
        $this->inFreshContainer(static fn() => GeneralUtility::makeInstance(CacheManager::class)->flushCaches());

        $jars = [];
        $latest = [];
        $bodies = [];
        $recorded = [];
        foreach ($steps as $step) {
            $offset = $step['time'] ?? 0;
            $step['sql'] = array_map(
                static fn(string $statement): string => preg_replace_callback(
                    '/\{time:(\d+)\}/',
                    static fn(array $match): string => (string)(time() - time() % 60 + (int)$match[1]),
                    $statement
                ),
                $step['sql'] ?? []
            );
            if (isset($step['ageSessions'])) {
                $step['sql'][] = 'UPDATE fe_sessions SET ses_tstamp = ses_tstamp - ' . $step['ageSessions'];
            }
            $step['sql'] = array_map(\TYPO3\CMS\RustOracle\Schema\SqlOfTheSystem::statement(...), $step['sql']);
            foreach ($step['sql'] as $statement) {
                $connection->executeStatement($statement);
            }
            if (!isset($step['url'])) {
                $step['globals'] = $this->executeBackendStep($step, $offset);
                $recorded[] = $step + ['database' => $this->observedTables()];
                $bodies[] = '';
                continue;
            }
            $browser = $step['browser'] ?? '';
            if (isset($step['backendUser'])) {
                [$step['session'], $cookie] = $this->backendSession($step['backendUser']);
                $jars[$browser]['be_typo_user'] = $cookie;
                $step['browserCookies'] = ['be_typo_user' => $cookie];
            }
            $forged = [];
            $resolve = $this->placeholderResolver($bodies, $latest[$browser] ?? [], $forged);
            $step['url'] = $this->resolveUrl($step['url']);
            $request = $step;
            foreach (['url', 'body', 'headers', 'cookies'] as $part) {
                if (isset($step[$part])) {
                    $request[$part] = $resolve($step[$part]);
                }
            }
            if ($forged !== []) {
                // the Rust side cannot repeat these: record them verbatim
                $step['body'] = $request['body'];
                $step['browserCookies'] = $forged;
                $jars[$browser] = $forged + ($jars[$browser] ?? []);
            }
            $request['cookies'] = isset($step['cookies'])
                ? $request['cookies'] + ($step['cookies'] === [] ? [] : $jars[$browser] ?? [])
                : $jars[$browser] ?? [];
            $response = $this->executeFrontendRequest($request, $offset);
            [$jars[$browser], $latest[$browser]] = $this->updateJar(
                $jars[$browser] ?? [],
                $latest[$browser] ?? [],
                $response['headers']['Set-Cookie'] ?? []
            );
            $bodies[] = $response['body'];
            $recorded[] = $step + ['response' => $response, 'database' => $this->observedTables()];
        }

        $this->assertRecorded($recorded);
        self::$scenarios[$this->dataName()] = [
            'configuration' => $configuration,
            'sql' => $sql,
            'steps' => $recorded,
        ] + ($sites === [] ? [] : ['sites' => $this->siteFiles()]) + $this->providedFiles();
        self::assertTrue(true);
    }

    /**
     * More files of a scenario.
     */
    protected function provideFiles(): void {}

    /**
     * These files, and the executions of the image tools.
     */
    protected function providedFiles(): array
    {
        return [];
    }

    /**
     * Fails when a scenario did not do what it is there for.
     */
    protected function assertRecorded(array $steps): void {}

    public static function tearDownAfterClass(): void
    {
        parent::tearDownAfterClass();
        $json = json_encode(
            ['environment' => self::$environment, 'scenarios' => self::$scenarios],
            JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR
        );
        $root = rtrim(ORIGINAL_ROOT, '/');
        $json = str_replace([Environment::getProjectPath(), $root], ['/instance', '/repository'], $json);
        file_put_contents(__DIR__ . '/../tests/fixtures/' . static::FIXTURE, $json . "\n");
    }

    /**
     * Runs a callback with the globals and services of a new request `$offset` seconds from now.
     */
    private function inFreshContainer(\Closure $callback, array $server = [], int $offset = 0): mixed
    {
        FrameworkState::push();
        FrameworkState::reset();
        unset($GLOBALS['LANG'], $GLOBALS['TYPO3_REQUEST'], $GLOBALS['BE_USER']);
        // It keeps the site of the first request
        \TYPO3\CMS\Core\Security\ContentSecurityPolicy\Scope::reset();
        $GLOBALS['_SERVER'] = $server + $GLOBALS['_SERVER'];
        try {
            $container = Bootstrap::init(ClassLoadingInformation::getClassLoader());
            $time = time() + $offset;
            $GLOBALS['EXEC_TIME'] = $time;
            $GLOBALS['SIM_EXEC_TIME'] = $time;
            $GLOBALS['ACCESS_TIME'] = $time - $time % 60;
            $GLOBALS['SIM_ACCESS_TIME'] = $GLOBALS['ACCESS_TIME'];
            $container->get(Context::class)->setAspect('date', new \TYPO3\CMS\Core\Context\DateTimeAspect(new \DateTimeImmutable('@' . $time)));
            return $callback($container);
        } finally {
            while (ob_get_level() > 1) {
                ob_end_clean();
            }
            FrameworkState::pop();
        }
    }

    private function executeFrontendRequest(array $request, int $offset): array
    {
        // A request that starts and ends in different seconds has two times.
        if (fmod(microtime(true), 1) > 0.3) {
            time_sleep_until(ceil(microtime(true)));
        }
        $uri = new Uri($request['url']);
        $query = [];
        parse_str($uri->getQuery(), $query);
        $server = $this->serverParams($request);
        return $this->inFreshContainer(function ($container) use ($request, $uri, $query, $server): array {
            $requestId = $container->get(RequestId::class);
            $globals = [
                'execTime' => $GLOBALS['EXEC_TIME'],
                'requestId' => $requestId->short,
                'microtime' => $requestId->microtime,
            ];
            $serverRequest = (new ServerRequest($uri, $request['method'], 'php://input', $request['headers'] ?? [], $server))
                ->withAttribute('typo3.testing.context', new InternalRequestContext())
                ->withCookieParams($request['cookies'])
                ->withQueryParams($query)
                ->withParsedBody($request['body'] ?? null)
                ->withUploadedFiles($this->uploadedFiles($request['uploadedFiles'] ?? []));
            try {
                $response = $this->handle($container->get(Application::class), $serverRequest);
            } catch (ImmediateResponseException $exception) {
                $response = $exception->getResponse();
            } catch (StatusException $exception) {
                return [
                    'exception' => [
                        'class' => get_class($exception),
                        'code' => $exception->getCode(),
                        'title' => $exception->getTitle(),
                        'message' => $exception->getMessage(),
                        'statusHeaders' => $exception->getStatusHeaders(),
                    ],
                    'headers' => [],
                    'body' => '',
                    'globals' => $globals + ['timeAfter' => time()],
                ];
            } catch (\Throwable $exception) {
                return [
                    'exception' => [
                        'class' => get_class($exception),
                        'code' => $exception->getCode(),
                        'message' => $exception->getMessage(),
                    ],
                    'headers' => [],
                    'body' => '',
                    'globals' => $globals + ['timeAfter' => time()],
                ];
            }
            return [
                'status' => $response->getStatusCode(),
                'headers' => $response->getHeaders(),
                'body' => (string)$response->getBody(),
                'globals' => $globals + ['timeAfter' => time()],
            ];
        }, $server, $offset);
    }

    /**
     * The uploaded files of a step.
     */
    protected function uploadedFiles(array $files): array
    {
        return [];
    }

    protected function handle(Application $application, ServerRequestInterface $request): ResponseInterface
    {
        return $application->handle($request);
    }

    /**
     * Data and command map or cache command of a backend user, or a file operation.
     */
    private function executeBackendStep(array $step, int $offset): array
    {
        if (array_intersect_key($step, ['renameFile' => 1, 'deleteFile' => 1, 'renameFolder' => 1, 'moveFolder' => 1]) !== []) {
            return $this->inFreshContainer(static function ($container) use ($step): array {
                $factory = $container->get(ResourceFactory::class);
                $folder = $factory->getFolderObjectFromCombinedIdentifier('1:/docs/');
                match (true) {
                    isset($step['renameFile']) => $factory->getFileObject(1)->rename($step['renameFile']),
                    isset($step['deleteFile']) => $factory->getFileObject(1)->delete(),
                    isset($step['renameFolder']) => $folder->rename($step['renameFolder']),
                    isset($step['moveFolder']) => $folder->moveTo($factory->getFolderObjectFromCombinedIdentifier($step['moveFolder'])),
                };
                return ['execTime' => $GLOBALS['EXEC_TIME']];
            }, [], $offset);
        }
        return $this->inFreshContainer(static function ($container) use ($step): array {
            $user = GeneralUtility::makeInstance(BackendUserAuthentication::class);
            $user->user = $user->getRawUserByUid($step['backendUserId'] ?? 1);
            $user->initializeUserSessionManager();
            $user->fetchGroupData();
            $user->workspace = 0;
            $GLOBALS['BE_USER'] = $user;
            $GLOBALS['LANG'] = $container->get(LanguageServiceFactory::class)->createFromUserPreferences($user);
            $container->get(Context::class)->setAspect('backend.user', new UserAspect($user));
            $dataHandler = GeneralUtility::makeInstance(DataHandler::class);
            $dataHandler->start($step['data'] ?? [], $step['commands'] ?? []);
            $dataHandler->process_datamap();
            $dataHandler->process_cmdmap();
            if (isset($step['clearCache'])) {
                $dataHandler->clear_cacheCmd($step['clearCache']);
            }
            self::assertSame([], $dataHandler->errorLog);
            return ['execTime' => $GLOBALS['EXEC_TIME']];
        }, [], $offset);
    }

    /**
     * @return array{array, string} the `be_sessions` row and the cookie of a logged-in backend user
     */
    private function backendSession(int $userId): array
    {
        $cookie = $this->inFreshContainer(function () use ($userId): string {
            $manager = UserSessionManager::create('BE');
            $session = $manager->elevateToFixatedUserSession($manager->createAnonymousSession(), $userId);
            return $session->getJwt(new \TYPO3\CMS\Core\Http\CookieScope('website.local', true, '/'));
        });
        return [$this->connection()->executeQuery('SELECT * FROM be_sessions')->fetchAssociative(), $cookie];
    }

    private function serverParams(array $request): array
    {
        $uri = new Uri($request['url']);
        $https = $uri->getScheme() === 'https';
        $server = [
            'DOCUMENT_ROOT' => Environment::getPublicPath(),
            'HTTP_HOST' => $uri->getHost(),
            'SERVER_NAME' => $uri->getHost(),
            'REMOTE_ADDR' => '127.0.0.1',
            'SCRIPT_NAME' => '/index.php',
            'SCRIPT_FILENAME' => Environment::getPublicPath() . '/index.php',
            'QUERY_STRING' => $uri->getQuery(),
            'REQUEST_URI' => $uri->getPath() . ($uri->getQuery() !== '' ? '?' . $uri->getQuery() : ''),
            'HTTPS' => $https ? 'on' : 'off',
        ];
        return ($request['server'] ?? []) + $server;
    }

    /**
     * `{cHash:id=2&foo=bar}` becomes the parameters without the id and their cHash.
     */
    private function resolveUrl(string $url): string
    {
        return preg_replace_callback('/\{cHash:id=\d+&([^}]+)\}/', static function (array $match): string {
            $hash = GeneralUtility::makeInstance(CacheHashCalculator::class)->generateForParameters(substr($match[0], 7, -1));
            return $match[1] . '&cHash=' . $hash;
        }, $url);
    }

    /**
     * `{requestToken}` is the request token of the latest login form, `{requestToken:N}` the one
     * of response N, `{cookie:<name>}` the latest value the browser received for a cookie,
     * `{forgedToken:<seconds>}` a token signed with a nonce of that age, `{field:<name>}` the
     * latest value of a form field, `{shownField:<name>}` that of the latest response, without which
     * the field is not sent, `{checkbox:<id>}` that of a checkbox, `{mail:<part>}` a part of
     * the latest mail, `{action}` the address of the latest form and `{honeypot}` the name of its
     * honeypot. Keys may be placeholders, too.
     */
    private function placeholderResolver(array $bodies, array $latest, array &$forged): \Closure
    {
        $resolve = static function (mixed $value) use (&$resolve, $bodies, $latest, &$forged): mixed {
            if (is_array($value)) {
                $keys = array_map(static fn(int|string $key): int|string => is_int($key) ? $key : $resolve($key), array_keys($value));
                return array_filter(
                    array_combine($keys, array_map($resolve, $value)),
                    static fn(mixed $resolved): bool => $resolved !== self::MISSING
                );
            }
            if (!is_string($value)) {
                return $value;
            }
            return preg_replace_callback(
                '/\{(requestToken|cookie|forgedToken|field|shownField|checkbox|mail|action|honeypot)(?::([^}]+))?\}/',
                static function (array $match) use ($bodies, $latest, &$forged): string {
                    if ($match[1] === 'cookie') {
                        return $latest[$match[2]] ?? '';
                    }
                    if ($match[1] === 'mail') {
                        return static::mailPart($match[2]);
                    }
                    if ($match[1] === 'forgedToken') {
                        $created = Nonce::create();
                        $nonce = new Nonce($created->binary, new \DateTimeImmutable('@' . (time() + (int)$match[2])));
                        $forged['typo3nonce_' . $nonce->getSigningIdentifier()->name] = $nonce->toHashSignedJwt();
                        return RequestToken::create('core/user-auth/fe')->toHashSignedJwt($nonce);
                    }
                    if ($match[1] === 'shownField') {
                        $shown = array_filter($bodies);
                        $pattern = '/name="' . preg_quote($match[2], '/') . '" value="([^"]*)"/';
                        return preg_match($pattern, (string)end($shown), $matches) ? htmlspecialchars_decode($matches[1]) : self::MISSING;
                    }
                    if ($match[1] === 'field' || $match[1] === 'checkbox') {
                        $pattern = $match[1] === 'field'
                            ? '/name="' . preg_quote($match[2], '/') . '" value="([^"]*)"/'
                            : '/id="' . preg_quote($match[2], '/') . '" name="[^"]*" value="([^"]*)"/';
                        foreach (array_reverse($bodies) as $body) {
                            if (preg_match($pattern, $body, $matches)) {
                                return htmlspecialchars_decode($matches[1]);
                            }
                        }
                        return '';
                    }
                    $candidates = isset($match[2]) ? [$bodies[(int)$match[2]]] : array_reverse($bodies);
                    if ($match[1] === 'action' || $match[1] === 'honeypot') {
                        $pattern = $match[1] === 'action' ? '/ action="([^"]*)"/' : '/ data-id="([A-Za-z0-9]{5,26})"/';
                        foreach ($candidates as $body) {
                            if (preg_match($pattern, $body, $matches)) {
                                return htmlspecialchars_decode($matches[1]);
                            }
                        }
                        return '';
                    }
                    foreach ($candidates as $body) {
                        if (preg_match('/name="__RequestToken" value="([^"]*)"/', $body, $matches)) {
                            return $matches[1];
                        }
                    }
                    return '';
                },
                $value
            );
        };
        return $resolve;
    }

    protected static function mailPart(string $part): string
    {
        return '';
    }

    /**
     * Applies `Set-Cookie` headers to the cookies a browser would send next.
     *
     * @return array{array<string, string>, array<string, string>} the jar and every latest value
     */
    private function updateJar(array $jar, array $latest, array $setCookies): array
    {
        foreach ($setCookies as $setCookie) {
            $parts = explode(';', $setCookie);
            [$name, $value] = explode('=', array_shift($parts), 2) + [1 => ''];
            $expired = $value === 'deleted';
            foreach ($parts as $part) {
                $expired = $expired || strcasecmp(trim($part), 'Max-Age=0') === 0;
            }
            if ($expired) {
                unset($jar[$name]);
            } else {
                $jar[$name] = $latest[$name] = urldecode($value);
            }
        }
        return [$jar, $latest];
    }

    private function additionalConfigurationFile(): string
    {
        return $this->instancePath . '/typo3conf/system/additional.php';
    }

    protected function connection(): Connection
    {
        return $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
    }

    protected function observedTables(): array
    {
        $connection = $this->connection();
        $rows = static fn(string $query): array => $connection->executeQuery($query)->fetchAllAssociative();
        return [
            'fe_sessions' => $rows('SELECT * FROM fe_sessions ORDER BY ses_id'),
            'fe_users' => $rows('SELECT uid, password, lastlogin, is_online, uc FROM fe_users ORDER BY uid'),
            'sys_log' => $rows('SELECT * FROM sys_log WHERE type NOT IN (1, 2) ORDER BY uid'),
            'pages' => $rows('SELECT uid, ' . $connection->quoteIdentifier('SYS_LASTCHANGED') . ' FROM pages ORDER BY uid'),
            'cache' => array_map(static fn(array $entry): array => $entry + [
                'tags' => array_column(
                    $connection->executeQuery('SELECT tag FROM cache_pages_tags WHERE identifier = ? ORDER BY tag', [$entry['identifier']])->fetchAllAssociative(),
                    'tag'
                ),
            ], $rows('SELECT identifier, expires FROM cache_pages ORDER BY identifier')),
        ];
    }

    /**
     * All non-empty tables without restrictions; cache tables are left out.
     */
    private function databaseContents(): array
    {
        $connection = $this->connection();
        $contents = [];
        foreach ($connection->createSchemaManager()->listTableNames() as $table) {
            if (str_starts_with($table, 'cache_') || $table === 'sys_registry') {
                continue;
            }
            $rows = $connection->executeQuery('SELECT * FROM ' . $connection->quoteIdentifier($table))->fetchAllAssociative();
            if ($rows !== []) {
                $contents[$table] = $rows;
            }
        }
        return $contents;
    }

    private function siteFiles(): array
    {
        $files = [];
        foreach (GeneralUtility::getAllFilesAndFoldersInPath([], $this->instancePath . '/typo3conf/sites/') as $file) {
            $files[substr($file, strlen($this->instancePath . '/typo3conf/sites/'))] = file_get_contents($file);
        }
        return $files;
    }

    protected function environment(): array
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
        return [
            'projectPath' => Environment::getProjectPath(),
            'publicPath' => Environment::getPublicPath(),
            'context' => (string)Environment::getContext(),
            'packages' => $packages,
            'schema' => \TYPO3\CMS\RustOracle\Schema\StoredSchema::statements($this->connection()),
            'tca' => $GLOBALS['TCA'],
            'confVars' => [
                'FE' => $GLOBALS['TYPO3_CONF_VARS']['FE'],
                'BE' => $GLOBALS['TYPO3_CONF_VARS']['BE'],
                'SYS' => $GLOBALS['TYPO3_CONF_VARS']['SYS'],
            ],
        ];
    }
}
