<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Frontend;

use TYPO3\CMS\Core\Cache\Backend\Typo3DatabaseBackend;
use TYPO3\CMS\Core\Error\PageErrorHandler\FluidPageErrorHandler;
use TYPO3\CMS\Core\Error\PageErrorHandler\PageContentErrorHandler;
use TYPO3\CMS\Core\Error\PageErrorHandler\RedirectLoginErrorHandler;
use TYPO3\CMS\RustOracleLogin\ErrorPageServer;

require_once __DIR__ . '/FrontendLoginOracleTest.php';
require_once __DIR__ . '/WebRequests.php';

/**
 * Records requests that end with an error on sites with error handlers: pages of the same and of other
 * sites, pages of another server, the redirect to a login page, and what the handlers do with error
 * pages that are errors themselves.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/frontend/oracle/ErrorPagesOracleTest.php
 */
final class ErrorPagesOracleTest extends FrontendLoginOracleTest
{
    use WebRequests;

    protected const FIXTURE = 'error-pages.json';

    protected const LANGUAGE_PRESETS = parent::LANGUAGE_PRESETS + [
        'FR' => ['id' => 2, 'title' => 'French', 'locale' => 'fr_FR.UTF8'],
    ];

    protected array $configurationToUseInTestInstance = [
        'SYS' => [
            'devIPmask' => '10.0.0.*',
            'caching' => ['cacheConfigurations' => ['pages' => ['backend' => Typo3DatabaseBackend::class]]],
        ],
        'HTTP' => ['handler' => ['oracle' => ErrorPageServer::class . '::create']],
    ];

    private const NOT_FOUND = 't3://page?uid=40';
    private const LOGIN_PAGE = 't3://page?uid=41';
    private const OTHER_SERVER = 'https://external.example';
    private const NOT_ACCESSIBLE = 'the error page itself is not accessible';


    public static function scenarios(): \Generator
    {
        yield from self::pageScenarios();
        yield from self::inaccessibleScenarios();
        yield from self::languageScenarios();
        yield from self::visitorScenarios();
        yield from self::statusScenarios();
        yield from self::externalScenarios();
        yield from self::configurationScenarios();
        yield from self::redirectScenarios();
        yield from self::policyScenarios();
    }

    /** A handler of type "Page" for each status. */
    private static function pages(array $sources): array
    {
        $handlers = [];
        foreach ($sources as $status => $source) {
            $handlers[] = ['errorCode' => $status, 'errorHandler' => 'Page', 'errorContentSource' => $source];
        }
        return $handlers;
    }

    private static function site(array $handlers, array $languages = [], string $base = 'http://website.local/', ?array $csp = null, int $root = 1): array
    {
        $language = static fn(string $name, string $base, array $more): array => [
            'languageId' => static::LANGUAGE_PRESETS[$name]['id'],
            'title' => static::LANGUAGE_PRESETS[$name]['title'],
            'navigationTitle' => '',
            'base' => $base,
            'locale' => static::LANGUAGE_PRESETS[$name]['locale'],
            'flag' => 'global',
        ] + $more;
        $languages += ['EN' => [], 'DE' => [], 'FR' => []];
        return [
            ['rootPageId' => $root, 'base' => $base],
            [
                $languages['EN'] + $language('EN', '/', []),
                $languages['DE'] + $language('DE', '/de/', ['fallbackType' => 'fallback', 'fallbacks' => '0']),
                $languages['FR'] + $language('FR', '/fr/', ['fallbackType' => 'strict', 'fallbacks' => '']),
            ],
            $handlers,
            [],
            $csp,
        ];
    }

    private static function scenario(array $steps, array $handlers, string $expected, array $options = []): array
    {
        $second = self::site($options['second'] ?? [], [], 'http://second.local/', null, 50);
        return [
            $steps,
            $options['configuration'] ?? [],
            $options['typoScript'] ?? [],
            $options['sql'] ?? [],
            ['oracle' => $options['site'] ?? self::site($handlers), 'second' => $second],
            $expected,
        ];
    }

    private static function pageScenarios(): \Generator
    {
        $missing = self::get_('/nowhere');
        $handlers = self::pages([404 => self::NOT_FOUND, 403 => self::LOGIN_PAGE]);
        yield 'page: missing page' => self::scenario([$missing], $handlers, 'Nothing here');
        yield 'page: cached error page' => self::scenario([
            $missing,
            self::get_('/not-found', ['time' => 1]),
            self::get_('/nowhere/else', ['time' => 2]),
            ['data' => ['tt_content' => [40 => ['header' => 'Changed error page']]], 'time' => 3],
            self::get_('/nowhere', ['time' => 4]),
            self::get_('/not-found', ['time' => 5]),
        ], $handlers, 'Changed error page');
        yield 'page: parameters of the request' => self::scenario([
            self::get_('/nowhere?foo=bar&type=98&L=1&id=2&MP=1-2&no_cache=1'),
            self::get_('/nowhere?tx_oracle[a][b]=%3Cscript%3E'),
            self::get_('/public?foo=bar&cHash=1234'),
            self::get_('/public?type=77'),
            self::get_('/?id=9'),
            self::get_('/?id=51'),
        ], $handlers, 'Nothing here');
        yield 'page: other methods' => self::scenario([
            self::post(['foo' => 'bar'], [], '/nowhere'),
            ['method' => 'HEAD'] + $missing,
            ['method' => 'PUT'] + $missing,
        ], $handlers, 'Nothing here');
        yield 'page: a request for JSON' => self::scenario(
            [self::get_('/nowhere', ['headers' => ['Accept' => 'application/json']])],
            $handlers,
            'Nothing here'
        );
        yield 'page: hidden page and folder requested' => self::scenario(
            [self::get_('/hidden'), self::get_('/storage'), self::get_('/folder-error'), self::get_('/members'), self::get_('/premium/child'), self::get_('/section/page')],
            $handlers,
            'Log in to see this'
        );
        yield 'page: shortcut' => self::scenario([$missing, $missing], self::pages([404 => 't3://page?uid=45']), 'Nothing here');
        yield 'page: link to a page' => self::scenario([$missing], self::pages([404 => 't3://page?uid=49']), 'Nothing here');
        yield 'page: mount point' => self::scenario([$missing], self::pages([404 => 't3://page?uid=52']), 'Nothing here', ['configuration' => ['FE' => ['enable_mount_pids' => true]]]);
        yield 'page: shortcut to another site' => self::scenario([$missing], self::pages([404 => 't3://page?uid=54']), 'Nothing on the second site');
        yield 'page: another site' => self::scenario(
            [$missing, self::get_('/de/nowhere'), self::get_('/fr/nowhere'), $missing],
            self::pages([404 => 't3://page?uid=51']),
            'Nothing on the second site'
        );
        yield 'page: https and user' => self::scenario([
            self::get_('https://website.local/nowhere'),
            self::get_('http://website.local:8080/nowhere'),
        ], [], 'Nothing here', ['site' => self::site($handlers, [], '/')]);
        yield 'page: more parts of the link' => self::scenario(
            [$missing],
            self::pages([404 => 't3://page?uid=40&foo=bar&type=98#c40']),
            'Nothing here'
        );
        yield 'page: all errors' => self::scenario([$missing, self::get_('/members')], self::pages([0 => self::NOT_FOUND]), 'Nothing here');
        yield 'page: one status before all errors' => self::scenario(
            [$missing, self::get_('/members')],
            self::pages([0 => self::NOT_FOUND, 403 => self::LOGIN_PAGE]),
            'Log in to see this'
        );
        yield 'page: no handler for the status' => self::scenario([$missing], self::pages([403 => self::LOGIN_PAGE]), 'The page did not exist');
    }

    private static function inaccessibleScenarios(): \Generator
    {
        $missing = self::get_('/nowhere');
        foreach ([
            'a page for members' => 't3://page?uid=43',
            'a hidden page' => 't3://page?uid=44',
            'a link to another server' => 't3://page?uid=46',
            'a folder' => 't3://page?uid=47',
            'an expired page' => 't3://page?uid=48',
            'a deleted page' => 't3://page?uid=55',
            'an unknown page' => 't3://page?uid=9999',
            'a page outside of all sites' => 't3://page?uid=20',
            'a slug nobody can build' => 't3://page?uid=53',
            'a page in a section for editors' => 't3://page?uid=57',
            'the current page' => 't3://page?uid=current',
            'no page' => 't3://page',
        ] as $name => $source) {
            yield 'inaccessible: ' . $name => self::scenario([$missing], self::pages([404 => $source]), self::NOT_ACCESSIBLE);
        }
        yield 'inaccessible: the error page itself' => self::scenario(
            [self::get_('/hidden-error'), self::get_('/members-error')],
            self::pages([404 => 't3://page?uid=44', 403 => 't3://page?uid=43']),
            self::NOT_ACCESSIBLE
        );
        yield 'inaccessible: with another error page' => self::scenario(
            [$missing, self::get_('/members')],
            self::pages([404 => 't3://page?uid=43', 403 => self::LOGIN_PAGE]),
            'Log in to see this'
        );
        yield 'inaccessible: with a redirect to the login' => self::scenario([$missing], [
            ...self::pages([404 => 't3://page?uid=43']),
            self::loginRedirect(),
        ], 'Log in to see this');
        yield 'inaccessible: a shortcut to a page for members' => self::scenario(
            [$missing],
            self::pages([404 => 't3://page?uid=13']),
            self::NOT_ACCESSIBLE
        );
        yield 'inaccessible: a request for JSON' => self::scenario(
            [self::get_('/nowhere', ['headers' => ['Accept' => 'application/json']])],
            self::pages([404 => 't3://page?uid=44']),
            self::NOT_ACCESSIBLE
        );
    }

    private static function languageScenarios(): \Generator
    {
        $steps = [self::get_('/de/nowhere'), self::get_('/fr/nowhere'), self::get_('/nowhere')];
        $handlers = self::pages([404 => self::NOT_FOUND]);
        yield 'language: translated, strict and default' => self::scenario($steps, $handlers, 'Nothing here');
        yield 'language: German is disabled' => self::scenario(
            [self::get_('/de/nowhere'), self::get_('/de/')],
            [],
            'Nothing here',
            ['site' => self::site($handlers, ['DE' => ['enabled' => false]])]
        );
        yield 'language: the default is disabled' => self::scenario(
            [self::get_('/nowhere'), self::get_('/')],
            [],
            'Hier ist nichts',
            ['site' => self::site($handlers, ['EN' => ['enabled' => false]])]
        );
        yield 'language: German is disabled for an administrator' => self::scenario(
            [self::get_('/de/nowhere', ['backendUser' => 1])],
            [],
            'Nothing here',
            ['site' => self::site($handlers, ['DE' => ['enabled' => false]])]
        );
        yield 'language: page without a translation' => self::scenario(
            [self::get_('/fr/public'), self::get_('/de/members')],
            self::pages([404 => 't3://page?uid=41', 403 => self::LOGIN_PAGE]),
            'Log in to see this'
        );
        yield 'language: German is disabled, but not on the site of the error page' => self::scenario(
            [self::get_('/de/nowhere')],
            [],
            'Nothing on the second site',
            ['site' => self::site(self::pages([404 => 't3://page?uid=51']), ['DE' => ['enabled' => false]])]
        );
        yield 'language: other hosts' => self::scenario(
            [self::get_('http://deutsch.local/nowhere')],
            [],
            'Hier ist nichts',
            ['site' => self::site($handlers, ['DE' => ['base' => 'http://deutsch.local/']])]
        );
    }

    private static function visitorScenarios(): \Generator
    {
        $home = self::get_('/');
        $handlers = self::pages([404 => self::NOT_FOUND, 403 => self::LOGIN_PAGE]);
        yield 'visitor: login on the error page' => self::scenario([
            self::get_('/members'),
            self::post(self::LOGIN, [], '/members'),
            self::get_('/nowhere'),
            self::get_('/premium'),
            self::post(['logintype' => 'logout'], [], '/members'),
        ], $handlers, 'Log in to see this');
        yield 'visitor: login refused on the error page' => self::scenario([
            self::get_('/members'),
            self::post(['pass' => 'wrong'] + self::LOGIN, [], '/members'),
        ], $handlers, 'Log in to see this');
        yield 'visitor: login on a missing page' => self::scenario([
            $home,
            self::post(self::LOGIN, [], '/nowhere'),
            self::get_('/members'),
            self::post(['logintype' => 'logout'], [], '/nowhere'),
        ], $handlers, 'Nothing here');
        yield 'visitor: login limit on a missing page' => self::scenario([
            $home,
            self::post(['pass' => 'wrong'] + self::LOGIN, [], '/nowhere'),
            self::post(self::LOGIN, [], '/'),
        ], $handlers, 'Everybody', ['configuration' => ['FE' => ['loginRateLimit' => 3]]]);
        yield 'visitor: session data on an error page' => self::scenario([
            self::post(['ses' => ['oracle' => 'first']], [], '/members'),
            $home,
            self::post(['ses' => ['oracle' => 'second']], [], '/nowhere'),
            $home,
        ], $handlers, 'Everybody');
        yield 'visitor: error page for members' => self::scenario([
            $home,
            self::login(),
            self::get_('/nowhere'),
            self::post(['logintype' => 'logout'], [], '/nowhere'),
        ], self::pages([404 => 't3://page?uid=43']), self::NOT_ACCESSIBLE);
        $as = ['backendUser' => 1];
        yield 'visitor: hidden error page for an administrator' => self::scenario(
            [self::get_('/nowhere', $as)],
            self::pages([404 => 't3://page?uid=44']),
            'Hidden error page'
        );
        yield 'visitor: an administrator below a restricted page' => self::scenario(
            [self::get_('/premium/child', $as), self::get_('/premium/child'), self::get_('/not-found')],
            $handlers,
            'Nothing here'
        );
        yield 'visitor: no cache on request' => self::scenario(
            [self::get_('/members?no_cache=1'), self::get_('/members')],
            $handlers,
            'Log in to see this',
            ['configuration' => ['FE' => ['disableNoCacheParameter' => false]]]
        );
        yield 'visitor: preview at another time' => self::scenario(
            [self::get_('/nowhere?ADMCMD_simTime=900000000&foo=1', $as)],
            self::pages([404 => 't3://page?uid=48']),
            'Expired'
        );
        yield 'visitor: preview for a group' => self::scenario([
            self::get_('/nowhere?ADMCMD_simUser=1', $as),
            self::get_('/nowhere?ADMCMD_simUser=1'),
        ], self::pages([404 => 't3://page?uid=45']), 'Nothing here');
        yield 'visitor: preview without a backend user' => self::scenario(
            [self::get_('/nowhere?ADMCMD_simTime=900000000&ADMCMD_simUser=1')],
            self::pages([404 => 't3://page?uid=48']),
            self::NOT_ACCESSIBLE
        );
        yield 'visitor: an administrator who does not want the cache' => self::scenario([
            self::get_('/nowhere', $as + ['server' => ['HTTP_CACHE_CONTROL' => 'no-cache']]),
            self::get_('/nowhere'),
        ], $handlers, 'Nothing here');
    }

    private static function statusScenarios(): \Generator
    {
        $home = self::get_('/');
        $withoutTemplate = ['sql' => ['DELETE FROM sys_template WHERE uid = 1']];
        yield 'status 500: page of the same site' => self::scenario([$home], self::pages([500 => self::NOT_FOUND]), self::NOT_ACCESSIBLE, $withoutTemplate);
        yield 'status 500: page of another site' => self::scenario([$home], self::pages([500 => 't3://page?uid=51']), 'Nothing on the second site', $withoutTemplate);
        yield 'status 500: page of another server' => self::scenario([$home], self::pages([500 => self::OTHER_SERVER . '/ok']), 'another server', $withoutTemplate);
        yield 'status 500: error page of a missing page' => self::scenario(
            [self::get_('/nowhere')],
            self::pages([404 => self::NOT_FOUND, 500 => 't3://page?uid=51']),
            self::NOT_ACCESSIBLE,
            $withoutTemplate
        );
        yield 'status 500: developer' => self::scenario(
            [self::get_('/', ['server' => ['REMOTE_ADDR' => '10.0.0.1']])],
            self::pages([500 => 't3://page?uid=51']),
            '',
            $withoutTemplate
        );
        $unavailable = ['configuration' => ['FE' => ['pageUnavailable_force' => true]]];
        yield 'status 503: page' => self::scenario([$home], self::pages([503 => self::NOT_FOUND]), self::NOT_ACCESSIBLE, $unavailable);
        yield 'status 503: page of another server' => self::scenario([$home], self::pages([503 => self::OTHER_SERVER . '/ok']), 'another server', $unavailable);
        yield 'status 503: developer' => self::scenario(
            [self::get_('/', ['server' => ['REMOTE_ADDR' => '10.0.0.1']])],
            self::pages([503 => self::NOT_FOUND]),
            'Everybody',
            $unavailable
        );
    }

    private static function externalScenarios(): \Generator
    {
        $missing = self::get_('/nowhere?foo=bar', ['cookies' => ['secret' => 'cookie']]);
        foreach ([
            'ok' => 'another server',
            'plain' => 'Plain',
            'untyped' => 'Untyped',
            'empty' => '',
            'headers?a=b' => 'Requested-By',
            'moved' => 'another server',
            'circle' => self::NOT_ACCESSIBLE,
            'refused' => self::NOT_ACCESSIBLE,
            'broken' => self::NOT_ACCESSIBLE,
            'missing' => self::NOT_ACCESSIBLE,
        ] as $path => $expected) {
            yield 'external: ' . $path => self::scenario([$missing], self::pages([404 => self::OTHER_SERVER . '/' . $path]), $expected);
        }
        yield 'external: a request of an error handler' => self::scenario(
            [self::get_('/nowhere', ['headers' => ['Requested-By' => 'TYPO3 Error Handler']])],
            self::pages([404 => self::OTHER_SERVER . '/ok']),
            self::NOT_ACCESSIBLE
        );
        yield 'external: a request that names somebody else' => self::scenario(
            [self::get_('/nowhere', ['headers' => ['Requested-By' => 'TYPO3 Error']])],
            self::pages([404 => self::OTHER_SERVER . '/ok']),
            'another server'
        );
        yield 'external: an address without a scheme' => self::scenario([$missing], self::pages([404 => 'external.example/ok']), 'another server');
        yield 'external: the requested address' => self::scenario(
            [self::get_('/nowhere')],
            self::pages([404 => 'http://website.local/nowhere']),
            self::NOT_ACCESSIBLE
        );
    }

    private static function configurationScenarios(): \Generator
    {
        $missing = self::get_('/nowhere');
        foreach ([
            'nothing' => '',
            'zero' => '0',
            'a mail address' => 'mailto:mail@example.com',
            'a telephone number' => 'tel:0123',
            'a file' => 't3://file?uid=1',
            'an unknown file' => 't3://file?uid=99',
            'a record' => 't3://record?identifier=news&uid=1',
            'an unknown handler' => 't3://other?uid=1',
            'a path' => '/not-found',
            'an address without scheme' => '//evil.example/ok',
            'JavaScript' => 'javascript:alert(1)',
            'an address with a header' => self::OTHER_SERVER . "/ok\r\nX-Evil: 1",
        ] as $name => $source) {
            yield 'configuration: source is ' . $name => self::scenario([$missing], self::pages([404 => $source]), '');
        }
        yield 'configuration: no source' => self::scenario([$missing], [['errorCode' => 404, 'errorHandler' => 'Page']], '');
        yield 'configuration: no handler' => self::scenario([$missing], [['errorCode' => 404]], 'The page did not exist');
        yield 'configuration: unknown type' => self::scenario([$missing], [['errorCode' => 404, 'errorHandler' => 'Other']], 'The page did not exist');
        yield 'configuration: class of the core for pages' => self::scenario([$missing], [
            ['errorCode' => 404, 'errorHandler' => 'PHP', 'errorPhpClassFQCN' => PageContentErrorHandler::class, 'errorContentSource' => self::NOT_FOUND],
        ], 'Nothing here');
        yield 'configuration: class with a leading backslash' => self::scenario([$missing], [['errorCode' => 404, 'errorHandler' => 'PHP', 'errorPhpClassFQCN' => '\\' . FluidPageErrorHandler::class]], '');
        yield 'configuration: class without a name' => self::scenario([$missing], [['errorCode' => 404, 'errorHandler' => 'PHP', 'errorPhpClassFQCN' => '']], '');
        yield 'configuration: class of the core for templates' => self::scenario([$missing], [
            [
                'errorCode' => 404, 'errorHandler' => 'PHP', 'errorPhpClassFQCN' => FluidPageErrorHandler::class,
                'errorFluidTemplate' => 'EXT:rust_oracle_login/Resources/Private/Templates/Error.html',
            ],
        ], 'Template of an error');
        yield 'configuration: class of the core for logins' => self::scenario([self::get_('/members')], [
            ['errorPhpClassFQCN' => RedirectLoginErrorHandler::class, 'errorHandler' => 'PHP'] + self::loginRedirect(),
        ], '');
    }

    private static function loginRedirect(array $options = []): array
    {
        return $options + ['errorCode' => 403, 'errorHandler' => 'LoginRedirect', 'loginRedirectTarget' => self::LOGIN_PAGE];
    }

    private static function redirectScenarios(): \Generator
    {
        $members = self::get_('/members');
        yield 'login redirect: visitor' => self::scenario([
            $members,
            self::get_('/premium/child'),
            self::get_('/any-login'),
            self::get_('/section/page'),
            self::get_('/nowhere'),
            self::get_('/de/members'),
            self::get_('https://website.local/members'),
        ], [self::loginRedirect()], '');
        yield 'login redirect: parameters of the request' => self::scenario([
            self::get_('/members?{cHash:id=3&foo=bar}&utm_source=a+b'),
            self::get_('/members?return_url=//evil.example/&{cHash:id=3&foo=%0d%0aSet-Cookie:%20a=b}'),
            self::get_('/members?{cHash:id=3&foo=%22%3E%3Cscript%3E%26%23}'),
            self::post(['foo' => 'bar'], [], '/members'),
        ], [self::loginRedirect(['loginRedirectParameter' => 'redirect_url'])], '');
        yield 'login redirect: a user without access' => self::scenario([
            self::get_('/'),
            self::login(),
            self::get_('/premium'),
            self::get_('/hide-at-login'),
        ], [self::loginRedirect()], 'not accessible with the provided credentials');
        yield 'login redirect: hidden at login' => self::scenario([
            self::get_('/'),
            self::login(),
            self::get_('/hide-at-login'),
        ], [self::loginRedirect()], 'not accessible with the provided credentials');
        yield 'login redirect: an administrator' => self::scenario([
            self::get_('/members', ['backendUser' => 1]),
            self::get_('/premium?ADMCMD_simUser=1'),
            self::get_('/premium?ADMCMD_simUser=-2'),
        ], [self::loginRedirect()], '');
        foreach ([
            'nothing' => '',
            'no page' => self::OTHER_SERVER . '/ok',
            'an unknown page' => 't3://page?uid=9999',
            'a hidden page' => 't3://page?uid=44',
            'a page for members' => 't3://page?uid=43',
            'a page of another site' => 't3://page?uid=51',
            'a shortcut' => 't3://page?uid=45',
            'a page with parameters' => 't3://page?uid=41&foo=bar&type=98#c41',
        ] as $name => $target) {
            yield 'login redirect: target is ' . $name => self::scenario([$members], [self::loginRedirect(['loginRedirectTarget' => $target])], '');
        }
        yield 'login redirect: no target' => self::scenario([$members], [['errorCode' => 403, 'errorHandler' => 'LoginRedirect']], '');
        yield 'login redirect: parameter without a name' => self::scenario([$members], [self::loginRedirect(['loginRedirectParameter' => ''])], '');
        yield 'login redirect: another status' => self::scenario([self::get_('/nowhere')], [self::loginRedirect(['errorCode' => 404])], '');
        yield 'login redirect: login page without this language' => self::scenario([self::get_('/fr/membres'), self::get_('/de/members')], [self::loginRedirect()], '', [
            'sql' => ["INSERT INTO pages (uid, pid, title, slug, doktype, sys_language_uid, l10n_parent, fe_group) VALUES (59, 1, 'Membres', '/membres', 1, 2, 3, '1')"],
        ]);
    }

    private static function policyScenarios(): \Generator
    {
        $steps = [self::get_('/nowhere'), self::get_('/nowhere'), self::get_('/not-found')];
        $policy = ['mutations' => [
            ['mode' => 'set', 'directive' => 'default-src', 'sources' => ["'self'"]],
            ['mode' => 'extend', 'directive' => 'script-src', 'sources' => ["'nonce-proxy'"]],
        ]];
        foreach (['enforce' => ['enforce' => $policy], 'report' => ['enforce' => false, 'report' => $policy]] as $name => $policy) {
            foreach (['page' => [self::NOT_FOUND, 'Nothing here'], 'inaccessible page' => ['t3://page?uid=43', self::NOT_ACCESSIBLE], 'other server' => [self::OTHER_SERVER . '/ok', '']] as $kind => [$source, $expected]) {
                yield 'policy: ' . $name . ', ' . $kind => self::scenario($kind === 'page' ? $steps : [$steps[0]], [], $expected, [
                    'site' => self::site(self::pages([404 => $source]), [], 'http://website.local/', $policy),
                ]);
            }
        }
    }

    protected function importFixtures(): void
    {
        parent::importFixtures();
        $this->importCSVDataSet(__DIR__ . '/ErrorFixtures/database.csv');
    }

    protected function assertRecorded(array $steps): void
    {
        $last = end($steps);
        self::assertStringContainsString($this->expected, $last['response']['body']);
    }
}
