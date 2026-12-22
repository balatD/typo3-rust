<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

use TYPO3\CMS\Core\Database\ConnectionPool;

require_once __DIR__ . '/BackendModulesOracleTest.php';
require_once __DIR__ . '/../../extbase/oracle/oracle_extension.php';

/**
 * Records the requests of a backend module whose controllers are Extbase controllers: module
 * templates and plain views, the TypoScript of the module, links, redirects, flash messages of
 * the session, access checks and rate limits.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/BackendExtbaseOracleTest.php
 */
final class BackendExtbaseOracleTest extends BackendModulesOracleTest
{
    protected const FIXTURE = 'backend-extbase.json';

    protected array $testExtensionsToLoad = [
        'typo3/sysext/extbase/Tests/Functional/Fixtures/Extensions/action_controller_test',
        'typo3/sysext/extbase/Tests/Functional/Fixtures/Extensions/action_controller_argument_test',
        'crates/extbase/oracle/Extensions/rust_oracle_extbase',
    ];

    private const TYPOSCRIPT = <<<'TYPOSCRIPT'
        module.tx_rustoracleextbase {
          settings.title = Module
          persistence.recursive = 9
        }
        module.tx_rustoracleextbase_oracle_extbase.settings.title = {$title}
        module.tx_rustoracleextbase_oracle_extbase.settings.class.wrap = [|]
        config.tx_extbase.mvc.oracle = 1
        [traverse(page, "uid") == 1]
          module.tx_rustoracleextbase.settings.condition = root page
        [request.getQueryParams()["x"] == "y"]
          module.tx_rustoracleextbase.settings.query = y
        [backend.user.isAdmin]
          module.tx_rustoracleextbase.settings.user = admin
        [global]
        TYPOSCRIPT;

    protected function setUp(): void
    {
        parent::setUp();
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('sys_template');
        $connection->update('sys_template', ['constants' => 'title = Constant title', 'config' => self::TYPOSCRIPT], ['pid' => 1]);
        $connection->executeStatement("UPDATE be_groups SET groupMods = groupMods || ',oracle_extbase'");
        // A page the editor may not see
        $connection->update('pages', ['perms_everybody' => 0, 'perms_groupid' => 0], ['uid' => 18]);
    }

    protected function environment(): array
    {
        $environment = parent::environment();
        $environment['confVars']['EXTCONF']['extbase'] = $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['extbase'];
        return $environment;
    }

    public static function scenarios(): \Generator
    {
        $https = 'https://localhost';
        $start = static fn(string $username): array => [
            ['GET', $https . '/typo3/login', ['compare' => false]],
            ['POST', $https . '/typo3/login?loginProvider=1433416747', ['body' => [
                'login_status' => 'login',
                'username' => $username,
                'p_field' => '',
                'userident' => self::PASSWORD,
                'loginRefresh' => '',
                '__RequestToken' => '{requestToken}',
                'commandLI' => '',
            ]]],
            ['GET', $https . '/typo3/main?token={token:/typo3/main}', ['headers' => ['Referer' => $https . '/typo3/login'], 'compare' => false]],
        ];
        $path = '/typo3/module/oracle/extbase';
        $request = static fn(string $route, string $query = '', array $body = []): array => [
            $body === [] ? 'GET' : 'POST',
            $https . $path . $route . '?token={token:' . $path . $route . '}' . ($query !== '' ? '&' . $query : ''),
            ['headers' => ['Referer' => $https . '/typo3/main']] + ($body !== [] ? ['body' => $body] : []),
        ];
        $module = $request('', 'id=1');
        $action = static fn(string $action, string $query = '', array $body = []): array
            => $request('', 'action=' . $action . '&controller=' . rawurlencode('Backend\\Module') . ($query !== '' ? '&' . $query : ''), $body);
        foreach (['admin', 'editor'] as $user) {
            yield $user => [[
                ...$start($user),
                $module,
                $request(''),
                $request('', 'id=1&x=y'),
                $action('plain', 'id=1'),
                $action('info', 'id=1&x=y&a%5Bb%5D=c'),
                $action('info', 'id=6'),
                $action('info', 'id=text'),
                $action('info', 'id=18'),
                $request('/Backend%5CModule/info', 'id=2&key=b'),
                $request('/Backend%5CModule/info', 'action=json'),
                $request('/Second/show'),
                $request('/Second/show', '', ['controller' => 'Backend\\Module', 'action' => 'json']),
                $action('info', '', ['id' => '2', 'x' => 'body', 'action' => 'plain']),
                $action('uris', 'id=2&keep=1'),
                $action('json'),
                $action('failed'),
                $action('forward'),
                $action('redirect', 'id=1'),
                $request('', 'controller=Second'),
                $request('', 'controller=Second&action=show'),
                $action('guarded'),
                $action('limited'),
                $action('limited'),
                array_replace_recursive($action('limited'), [2 => ['server' => ['REMOTE_ADDR' => '10.0.0.1']]]),
                $action('status'),
                $action('flash'),
                $action('messages'),
                $action('messages'),
            ]];
            yield $user . ' refused' => [[
                ...$start($user),
                $module,
                $action('secret'),
                $request('/Backend%5CModule/info', 'action=secret'),
                $request('/Backend%5CModule/info', 'controller=Second'),
                $action('Index'),
                $request('', 'controller=Plugin&action=list'),
                $action('exception'),
            ]];
            yield $user . ' form' => [[...$start($user), $module, $action('form')]];
        }
    }
}
