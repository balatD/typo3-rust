<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

use TYPO3\CMS\Backend\Routing\Router;
use TYPO3\CMS\Core\Database\ConnectionPool;

require_once __DIR__ . '/BackendModulesOracleTest.php';
require_once __DIR__ . '/SudoModeRecording.php';
foreach (glob(__DIR__ . '/Extensions/rust_oracle_access/Classes/*.php') as $file) {
    require_once $file;
}

/**
 * Records the backend routes of an extension with every access option: login, token, methods,
 * referrer, sudo mode, inherited module access, redirects after login, placeholders with defaults
 * and requirements, aliases, and the addresses of them.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/BackendAccessOracleTest.php
 */
final class BackendAccessOracleTest extends BackendModulesOracleTest
{
    protected const FIXTURE = 'backend-access.json';

    protected array $testExtensionsToLoad = ['crates/backend/oracle/Extensions/rust_oracle_access'];

    protected function setUp(): void
    {
        parent::setUp();
        $this->get(ConnectionPool::class)->getConnectionForTable('be_groups')
            ->executeStatement("UPDATE be_groups SET groupMods = groupMods || ',access_module'");
    }

    protected function observedTables(): array
    {
        return SudoModeRecording::sessions(parent::observedTables());
    }

    protected function environment(): array
    {
        $environment = parent::environment();
        $router = $this->get(Router::class);
        foreach ($router->getRoutes() as $identifier => $route) {
            $environment['routes'][$identifier] += [
                'defaults' => $route->getDefaults(),
                'requirements' => $route->getRequirements(),
            ];
        }
        foreach ($router->getRouteCollection()->getAliases() as $alias => $target) {
            $environment['routes'][$target->getId()]['aliases'][] = $alias;
        }
        return $environment;
    }

    public static function scenarios(): \Generator
    {
        $https = 'https://localhost';
        $login = static fn(string $username, string $query = ''): array => ['POST', $https . '/typo3/login?loginProvider=1433416747' . $query, ['body' => [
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
        $module = ['GET', $https . '/typo3/module/access?token={token:/typo3/module/access}', ['headers' => ['Referer' => $https . '/typo3/main']]];
        $start = static fn(string $username): array => [$loginPage, $login($username), $main, $module];
        $request = static fn(string $method, string $path, string $query = '', array $options = []): array => [
            $method,
            $https . $path . ($query !== '' ? '?' . $query : ''),
            $options + ['headers' => ['Referer' => $https . '/typo3/main']],
        ];
        // With the token of the link on the page of the module
        $page = static fn(string $path, string $query = '', string $method = 'GET', array $options = []): array
            => $request($method, $path, 'token={token:' . $path . '}' . ($query !== '' ? '&' . $query : ''), $options);
        $paths = [
            '/typo3/access/list',
            '/typo3/access/detail/1',
            '/typo3/access/invoke',
            '/typo3/access/public',
            '/typo3/install.php',
            '/typo3/access/admin-module',
            '/typo3/access/user-module',
            '/typo3/access/unknown-module',
            '/typo3/access/sudo',
            '/typo3/module/access',
            '/typo3/module/access-admin',
            '/typo3/module/access/detail/5',
            '/typo3/ajax/access/info',
            '/typo3/ajax/access/admin-module',
        ];

        yield 'without login' => [[
            ...array_map(static fn(string $path): array => $request('GET', $path), $paths),
            $request('GET', '/typo3/access/list', 'token=dummyToken'),
            $request('GET', '/typo3/access/list', 'id=1&other=2&filter%5Bname%5D=a&filter%5Bother%5D=b'),
            $request('POST', '/typo3/access/post'),
            $request('GET', '/typo3/access/post'),
            $request('POST', '/typo3/ajax/access/post', '', ['body' => ['token' => 'dummyToken']]),
        ]];
        yield 'redirect after login' => [[
            $request('GET', '/typo3/access/list', 'id=1&other=2&filter%5Bname%5D=a&filter%5Bother%5D=b', ['compare' => false]),
            $request('GET', '/typo3/login', 'redirect=access_list&redirectParams=id%3D1%26other%3D2%26filter%255Bname%255D%3Da%26filter%255Bother%255D%3Db', ['compare' => false]),
            $login('admin', '&redirect=access_list&redirectParams=id%3D1%26other%3D2%26filter%255Bname%255D%3Da%26filter%255Bother%255D%3Db'),
        ]];
        foreach (['admin', 'editor'] as $user) {
            yield $user => [[
                ...$start($user),
                $page('/typo3/access/list'),
                $page('/typo3/access/detail/1'),
                $page('/typo3/access/detail/2/long', 'item=9'),
                $page('/typo3/access/invoke'),
                $request('GET', '/typo3/access/public'),
                $request('GET', '/typo3/install.php'),
                $page('/typo3/access/admin-module'),
                $page('/typo3/access/user-module'),
                $page('/typo3/access/unknown-module'),
                $page('/typo3/access/error'),
                $page('/typo3/module/access-admin'),
                $page('/typo3/module/access/detail/5', 'id=1'),
                $page('/typo3/ajax/access/info', 'a%5Bb%5D=c', 'GET', ['headers' => ['X-Oracle' => 'header']]),
                $page('/typo3/ajax/access/admin-module'),
                $page('/typo3/access/post', 'q=1', 'POST', ['body' => ['a' => ['b' => 'c'], 'q' => '2']]),
            ]];
            yield $user . ' without token' => [[
                ...$start($user),
                ...array_map(static fn(string $path): array => $request('GET', $path), $paths),
                ...array_map(static fn(string $path): array => $request('GET', $path, 'token=wrong'), $paths),
                // the token of another route
                $request('GET', '/typo3/access/list', 'token={token:/typo3/access/invoke}'),
                $request('GET', '/typo3/ajax/access/info', 'token={token:/typo3/access/list}'),
                // in the header and the body
                $request('GET', '/typo3/access/invoke', '', ['headers' => ['X-CSRF-Token' => 'wrong']]),
                $request('POST', '/typo3/access/post', '', ['body' => ['token' => '{token:/typo3/access/post}']]),
                $request('POST', '/typo3/access/post', '', ['body' => ['token' => 'wrong']]),
            ]];
        }
        yield 'methods' => [[
            ...$start('admin'),
            $page('/typo3/access/post'),
            $page('/typo3/access/post', '', 'HEAD'),
            $page('/typo3/access/post', '', 'PUT'),
            $page('/typo3/access/post', '', 'DELETE'),
            $page('/typo3/ajax/access/post'),
            $page('/typo3/ajax/access/post', '', 'POST'),
            $page('/typo3/module/access/detail/5', '', 'POST'),
            $page('/typo3/module/access/detail/5', '', 'HEAD'),
        ]];
        $detail = 'token={token:/typo3/access/detail/1}';
        $file = 'token={token:/typo3/access/file/a.b.txt}';
        yield 'paths' => [[
            ...$start('admin'),
            $request('GET', '/typo3/access/detail/12', $detail),
            $request('GET', '/typo3/access/detail/12/', $detail),
            $request('GET', '/typo3/access/detail/12/a%2Fb', $detail),
            $request('GET', '/typo3/access/detail/12/%C3%A4%20b', $detail),
            $request('GET', '/typo3/access/detail/12/a/b', $detail),
            $request('GET', '/typo3/access/detail/text', $detail),
            $request('GET', '/typo3/access/detail/12%0A', $detail),
            $request('GET', '/typo3/access/detail/', $detail),
            $request('GET', '/typo3/access/detail', $detail),
            $request('GET', '/typo3/access/file/a.b.txt', $file),
            $request('GET', '/typo3/access/file/a.b.json', $file),
            $request('GET', '/typo3/access/file/a.b.xml', $file),
            $request('GET', '/typo3/access/file/A.txt', $file),
            $request('GET', '/typo3/access/file/a.txtx', $file),
            $request('GET', '/typo3/access/list/', 'token={token:/typo3/access/list}'),
            $request('GET', '/typo3//access/list', 'token={token:/typo3/access/list}'),
            $request('GET', '/typo3/ACCESS/list', 'token={token:/typo3/access/list}'),
        ]];
        yield 'referrer' => [[
            ...$start('admin'),
            $page('/typo3/access/referrer'),
            $page('/typo3/access/referrer', '', 'GET', ['headers' => []]),
            $page('/typo3/access/referrer', '', 'GET', ['headers' => ['Referer' => 'https://example.com/']]),
            $page('/typo3/access/referrer', '', 'GET', ['headers' => ['Referer' => $https . '/']]),
            $page('/typo3/access/refresh', '', 'GET', ['headers' => ['Referer' => 'https://example.com/']]),
        ]];
        $follow = static fn(string $path, string $method = 'GET', array $options = []): array => [$method, $https . '{url:' . $path . '}', $options + ['headers' => ['Referer' => $https . '/typo3/main']]];
        // The token of a link to an alias is that of the alias, the route expects its own
        yield 'aliases' => [[
            ...$start('admin'),
            $follow('/typo3/access/list'),
            $follow('/typo3/module/access'),
        ]];
        yield 'sudo mode' => [[
            ...$start('editor'),
            $page('/typo3/access/sudo', 'a=b', 'POST', ['body' => ['c' => 'd']]),
            $follow('/typo3/sudo-mode/module'),
            $follow('/typo3/ajax/sudo-mode/verify', 'POST', ['body' => ['password' => 'wrong']]),
            $page('/typo3/access/sudo'),
            $follow('/typo3/sudo-mode/module'),
            $follow('/typo3/ajax/sudo-mode/verify', 'POST', ['body' => ['password' => self::PASSWORD]]),
            $follow('/typo3/sudo-mode/apply'),
            $page('/typo3/access/sudo'),
        ]];
    }
}
