<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Belog;

use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\RustOracle\Backend\BackendModulesOracleTest;
use TYPO3\CMS\RustOracle\Extbase\ExtbaseRecording;

require_once __DIR__ . '/../../backend/oracle/BackendModulesOracleTest.php';
require_once __DIR__ . '/../../extbase/oracle/oracle_extension.php';
require_once __DIR__ . '/../../extbase/oracle/ExtbaseRecording.php';

/**
 * Records the log module (`system_log`) of EXT:belog: the list with all filters, the log of a page,
 * the filters kept for the user, deleting messages, the messages with markup and substitutions,
 * for an administrator and an editor.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/belog/oracle/BelogOracleTest.php
 */
final class BelogOracleTest extends BackendModulesOracleTest
{
    use ExtbaseRecording;

    protected const FIXTURE = '../../../belog/tests/fixtures/belog.json';

    /** 2024-03-10 12:00:00 UTC */
    private const NOON = 1710072000;

    protected array $coreExtensionsToLoad = ['fluid_styled_content', 'belog', 'beuser'];

    protected function setUp(): void
    {
        parent::setUp();
        self::switchCli(false);
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('sys_log');
        $connection->executeStatement("UPDATE be_groups SET groupMods = groupMods || ',system_log'");
        $connection->insert('be_groups', ['uid' => 2, 'pid' => 0, 'title' => 'Group <b>without</b> members']);
        $connection->insert('be_groups', ['uid' => 3, 'pid' => 0, 'title' => 'Parent', 'subgroup' => '1']);
        $connection->insert('be_users', ['uid' => 3, 'pid' => 0, 'username' => 'name<i>x</i>', 'usergroup' => '3', 'email' => '', 'lang' => 'default']);
        $entries = [
            ['details' => 'Record "%s" (%s) was updated. <b>%s</b>', 'log_data' => json_encode(['<i>Title</i>', 'tt_content:1', '"quoted" & more', 'history' => 7]), 'tablename' => 'tt_content', 'recuid' => 1, 'type' => 1, 'action' => 2, 'channel' => 'content', 'event_pid' => 1, 'userid' => 2],
            ['details' => 'Core: Exception handler (WEB): Uncaught TYPO3 Exception: #1 <script>alert(1)</script>', 'type' => 5, 'error' => 2, 'channel' => 'php', 'level' => 'error', 'userid' => 0, 'event_pid' => -1],
            ['details' => 'Core: Exception handler (WEB): Uncaught TYPO3 Exception: #1 <script>alert(1)</script>', 'type' => 5, 'error' => 2, 'channel' => 'php', 'level' => 'error', 'userid' => 1, 'event_pid' => -1],
            ['details' => 'A warning of 100%', 'type' => 5, 'error' => 1, 'channel' => 'php', 'level' => 'warning', 'userid' => 1, 'event_pid' => -1],
            ['details' => 'Login-attempt from ###IP###, username \'%s\', password not accepted!', 'log_data' => json_encode(['"><img src=x>']), 'type' => 255, 'action' => 3, 'error' => 3, 'channel' => 'user', 'level' => 'warning', 'IP' => '192.168.0.17', 'userid' => 0, 'event_pid' => -1],
            ['details' => 'Uploading file "%s" to "%s"', 'log_data' => json_encode(['/secret/path/file <b>.txt', '/other/folder/']), 'type' => 2, 'action' => 1, 'channel' => 'file', 'userid' => 2, 'event_pid' => -1],
            ['details' => 'Serialized %s and %s', 'log_data' => serialize(['one', 'two']), 'type' => 1, 'channel' => 'content', 'userid' => 99, 'event_pid' => 2, 'tablename' => 'pages'],
            ['details' => 'By another user {name}', 'log_data' => json_encode(['originalUser' => 1, 'name' => '<u>placeholder</u>']), 'type' => 1, 'channel' => 'content', 'userid' => 2, 'event_pid' => 14, 'tablename' => 'pages'],
            ['details' => 'By a deleted user', 'log_data' => json_encode(['originalUser' => 98]), 'type' => 1, 'channel' => 'content', 'userid' => 3, 'event_pid' => 4, 'tablename' => 'tt_content', 'level' => 'emergency'],
            ['details' => 'On a page the editor may not see', 'type' => 1, 'channel' => 'content', 'userid' => 1, 'event_pid' => 18, 'tablename' => 'pages', 'level' => 'notice'],
            ['details' => 'Broken data %s', 'log_data' => 'x', 'type' => 1, 'channel' => 'content', 'userid' => 1, 'event_pid' => 6, 'tablename' => 'pages', 'level' => 'debug'],
            ['details' => 'Wrong level', 'log_data' => json_encode(['a' => ['nested' => 1]]), 'type' => 4, 'error' => -1, 'channel' => 'own <b>channel</b>', 'level' => 'own', 'userid' => 1, 'event_pid' => 0, 'workspace' => 3],
        ];
        foreach ($entries as $index => $entry) {
            $connection->insert('sys_log', $entry + ['tstamp' => self::NOON + ($index % 4) * 40000 + $index, 'level' => 'info', 'IP' => '127.0.0.1', 'error' => 0]);
        }
        for ($index = 0; $index < 60; $index++) {
            $connection->insert('sys_log', ['details' => 'Entry number ' . $index, 'tstamp' => self::NOON - 86400 * 20 + $index, 'type' => 1, 'channel' => 'default', 'level' => 'info', 'userid' => 1, 'event_pid' => 5, 'tablename' => 'pages']);
        }
        $connection->update('pages', ['perms_groupid' => 0], ['uid' => 18]);
    }

    protected function tearDown(): void
    {
        self::switchCli(true);
        parent::tearDown();
    }

    protected function environment(): array
    {
        $environment = parent::environment();
        $environment['cli'] = false;
        $environment['confVars']['EXTCONF']['extbase'] = $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['extbase'] ?? [];
        $environment['persistenceClasses'] = self::persistenceClasses($this->get(PackageManager::class));
        return $environment;
    }

    public static function scenarios(): \Generator
    {
        $https = 'https://localhost';
        $start = static fn(string $username): array => [
            ['GET', $https . '/typo3/login', ['compare' => false]],
            ['POST', $https . '/typo3/login?loginProvider=1433416747', ['compare' => false, 'body' => [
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
        $headers = ['headers' => ['Referer' => $https . '/typo3/main']];
        $path = '/typo3/module/system/log';
        $request = static fn(string $method, string $route, array $query = [], ?array $body = null): array => [
            $method,
            $https . $path . $route . '?token={token:' . $path . $route . '}' . ($query !== [] ? '&' . http_build_query($query) : ''),
            $headers + ($body !== null ? ['body' => $body] : []),
        ];
        $list = static fn(array $query = []): array => $request('GET', '', $query);
        $field = static fn(string $name): string => '{field:__referrer[' . $name . ']}';
        // the form of the filters
        $filter = static fn(array $constraint, array $more = []): array => $request('POST', '/BackendLog/list', [], $more + [
            '__referrer' => [
                '@extension' => $field('@extension'),
                '@controller' => $field('@controller'),
                '@action' => $field('@action'),
                'arguments' => $field('arguments'),
                '@request' => $field('@request'),
            ],
            '__trustedProperties' => '{field:__trustedProperties}',
            'constraint' => $constraint + ['userOrGroup' => '0', 'number' => '50', 'pageId' => '0', 'channel' => '', 'level' => 'debug', 'manualDateStart' => '', 'manualDateStop' => ''],
            'operation' => 'filter',
        ]);
        $delete = static fn(array $body, string $method = 'POST'): array => $request($method, '/BackendLog/deleteMessage', [], $body);
        $page = static fn(int $page, int $depth = 0): array => ['pageId' => (string)$page, 'depth' => (string)$depth];
        $filters = [
            $filter([]),
            $filter(['userOrGroup' => '-1']),
            $filter(['userOrGroup' => 'us-2']),
            $filter(['userOrGroup' => 'gr-1']),
            $filter(['userOrGroup' => 'gr-2']),
            $filter(['userOrGroup' => 'gr-3']),
            $filter(['userOrGroup' => 'xx-3']),
            $filter(['number' => '100', 'channel' => 'php']),
            $filter(['number' => '-1', 'channel' => 'php']),
            $filter(['number' => '0', 'channel' => 'php']),
            $filter(['channel' => 'own <b>channel</b>']),
            $filter(['level' => 'warning']),
            $filter(['level' => 'emergency']),
            $filter(['level' => '']),
            $filter(['manualDateStart' => '2024-03-10T12:00:01', 'manualDateStop' => '2024-03-10T23:59:59']),
            $filter(['manualDateStart' => '2024-03-11T00:00:00']),
            $filter(['manualDateStop' => '2024-03-01T00:00:00']),
            // the end before the start counts as now
            $filter(['manualDateStart' => '2024-03-11T00:00:00', 'manualDateStop' => '2024-03-10T00:00:00']),
            $list(),
        ];
        $pages = [
            $filter($page(1)),
            $filter($page(1, 1)),
            $filter($page(1, 999)),
            $filter($page(2, 4) + ['userOrGroup' => 'us-2']),
            $filter($page(6)),
            // a page without access, and one that does not exist
            $filter($page(18)),
            $filter($page(18, 1)),
            $filter($page(6, 1)),
            $filter($page(999)),
            $filter($page(0, 3)),
        ];
        foreach (['admin', 'editor'] as $user) {
            yield $user . ' filters' => [[...$start($user), $list(), ...$filters, $filter(['channel' => 'php'], ['operation' => 'reset-filters']), $list()]];
            yield $user . ' pages' => [[...$start($user), $list(), ...$pages, $list()]];
            yield $user . ' links' => [[
                ...$start($user),
                // the link of the system information
                $list(['constraint' => ['channel' => 'php']]),
                $list(),
                $list(['constraint' => ['pageId' => '1']]),
                $list(['operation' => 'reset-filters']),
                $list(['constraint' => ['pageId' => '1', 'unknown' => 'x']]),
                $list(['constraint' => ['number' => 'many']]),
                $list(['constraint' => ['manualDateStart' => 'yesterday']]),
                $list(['constraint' => ['startTimestamp' => '5', 'endTimestamp' => '1710072000', 'workspaceUid' => '3']]),
                $list(['constraint' => 'x']),
                $list(['id' => '18']),
                $request('GET', '/BackendLog/list', ['constraint' => ['pageId' => '2']]),
            ]];
            yield $user . ' delete' => [[
                ...$start($user),
                $list(['constraint' => ['pageId' => '1']]),
                $list(['operation' => 'reset-filters']),
                $delete(['errorUid' => '2']),
                $list(),
                // the address of the client is not part of the stored text
                $delete(['errorUid' => '5']),
                $list(),
                $delete(['errorUid' => '2']),
                $list(),
                // an entry of a page the editor may not see
                $delete(['errorUid' => '10']),
                $delete(['errorUid' => 'x']),
                $delete([]),
                $delete(['errorUid' => '4'], 'GET'),
                $delete(['errorUid' => '4'], 'PUT'),
                $request('GET', '/BackendLog/deleteMessage', ['errorUid' => '4']),
                ['POST', $https . $path . '/BackendLog/deleteMessage?token=wrong', $headers + ['body' => ['errorUid' => '4']]],
                ['POST', $https . $path . '/BackendLog/deleteMessage?token={token:' . $path . '}', $headers + ['body' => ['errorUid' => '4']]],
                $list(),
            ]];
        }
        yield 'editor without access' => [[
            ...$start('editor'),
            [$list()[0], $list()[1], $headers + ['sql' => ["UPDATE be_groups SET groupMods = 'web_layout'"]]],
            $filter($page(1)),
            $delete(['errorUid' => '4']),
        ]];
        yield 'broken settings' => [[
            ...$start('admin'),
            ['POST', $https . '/typo3/ajax/usersettings/process?token={token:/typo3/ajax/usersettings/process}', ['compare' => false, 'body' => ['action' => 'set', 'key' => 'moduleData.system_log.constraint', 'value' => 'O:8:"stdClass":0:{}']]],
            $list(),
        ], ['admin' => 'options.pageTree.showPageIdWithTitle = 1']];
    }
}
