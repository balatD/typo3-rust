<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

use TYPO3\CMS\Core\Database\ConnectionPool;

require_once __DIR__ . '/BackendModulesOracleTest.php';

/**
 * Records the bookmarks of the toolbar: list, changes and groups.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/BookmarksOracleTest.php
 */
final class BookmarksOracleTest extends BackendModulesOracleTest
{
    protected const FIXTURE = 'bookmarks.json';

    private const OWN = '00000000-0000-5000-8000-000000000001';
    private const SECOND = '00000000-0000-5000-8000-000000000002';
    private const OTHER = '00000000-0000-5000-8000-000000000003';

    protected array $coreExtensionsToLoad = ['fluid_styled_content', 'filelist', 'info', 'belog', 'beuser', 'tstemplate'];

    protected function setUp(): void
    {
        parent::setUp();
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('sys_be_shortcuts');
        $uid = 0;
        // the owner, the route, the arguments, the title, the number of the group
        foreach ([1, 2] as $user) {
            foreach ([
                ['records', '{"id":2,"table":"tt_content"}', 'Records <b>', 0],
                ['web_layout', '{"id":"9"}', '', 0],
                ['web_layout', '{"id":999}', 'Missing page', 0],
                ['web_list', '[]', 'Alias', 0],
                ['record_edit', '{"edit":{"tt_content":{"60":"edit"}},"returnUrl":"/typo3/"}', 'Content', 0],
                ['record_edit', '{"edit":{"tt_content":{"60,":"edit"}}}', 'Comma', 0],
                ['record_edit', '{"edit":{"tt_content":{"999":"edit"}}}', 'Missing record', 0],
                ['record_edit', '{"edit":{"pages":{"5":"edit"}}}', 'Page', 2],
                ['record_edit', '{"edit":{"pages":{"6":"new"}}}', 'New page', 5],
                ['record_edit', '{"edit":{"tt_content":{"-60":"new"}}}', 'After', 0],
                ['record_edit', '{"edit":{"be_users":{"1":"edit"}}}', 'User', 0],
                ['record_edit', '{"edit":{"unknown":{"1":"edit"}}}', 'Unknown table', 0],
                ['record_edit', '{"edit":{"sys_category":{"7":"edit"}}}', 'Hidden category', 0],
                ['record_edit', '{"edit":"text"}', 'No record', 0],
                ['file_edit', '{"target":"1:/a.txt"}', 'File', 0],
                ['media_management', '{"id":"1:/"}', 'Media', 0],
                ['media_management', '{"id":"1:/missing/"}', 'Missing folder', 0],
                ['media_management', '{"id":"9:/"}', 'Missing storage', 0],
                ['media_management', '{"id":"0:/typo3/"}', 'Fallback storage', 0],
                ['media_management', '{}', 'Media without folder', 0],
                ['system_log', '{"constraint":{"number":"50"}}', 'Log', 0],
                ['site_configuration.edit', '{"site":"modules"}', 'Site', 0],
                ['unknown', '{}', 'Unknown route', 0],
                ['ajax_bookmark_list', '{}', 'No module', 0],
                ['records', 'text', 'No JSON', 0],
                ['records', '"text"', 'No array', 0],
                ['records', '{"id":3}', 'For all', -100],
                ['web_layout', '{"id":9}', 'Read only for all', -100],
                ['system_log', '{}', 'Log for all', -2],
                ['records', '{"id":4}', 'Removed global group', -7],
                ['records', '{"id":60}', 'Page outside of the mounts', -100],
                ['records', '{"id":61}', 'Page nobody may see', -100],
            ] as $index => [$route, $arguments, $title, $group]) {
                $connection->insert('sys_be_shortcuts', ['uid' => ++$uid, 'userid' => $user, 'route' => $route, 'arguments' => $arguments, 'description' => $title, 'sc_group' => $group, 'sorting' => 100 - $index]);
            }
        }
        foreach ([[self::OWN, 'Own <b>', 2], [self::SECOND, 'Second', 1], ['1', 'By number', 3]] as [$uuid, $label, $sorting]) {
            foreach ([1, 2] as $user) {
                $uuidOfUser = substr($uuid, 0, -1) . ($user === 1 ? '' : 'a') . substr($uuid, -1);
                $connection->insert('sys_be_shortcuts_group', ['uuid' => strlen($uuid) > 1 ? substr($uuidOfUser, -36) : ($user . '-' . $uuid), 'userid' => $user, 'label' => $label . $user, 'sorting' => $sorting]);
            }
        }
        $connection->insert('sys_be_shortcuts_group', ['uuid' => self::OTHER, 'userid' => 3, 'label' => 'Of another user', 'sorting' => 1]);
        $connection->update('sys_be_shortcuts', ['group_uuid' => self::SECOND], ['uid' => 1]);
        $connection->update('sys_be_shortcuts', ['group_uuid' => self::OTHER], ['uid' => 2]);
        $connection->insert('sys_be_shortcuts', ['uid' => 100, 'userid' => 3, 'route' => 'records', 'arguments' => '{"id":1}', 'description' => 'Of another user']);
        $connection->insert('sys_be_shortcuts', ['uid' => 101, 'userid' => 3, 'route' => 'records', 'arguments' => '{"id":5}', 'description' => 'Global of another user', 'sc_group' => -100]);
        $connection->insert('sys_be_shortcuts', ['uid' => 90, 'userid' => 3, 'route' => 'unknown', 'arguments' => '{}', 'description' => 'Global without a page', 'sc_group' => -100]);
        $connection->insert('pages', ['uid' => 60, 'pid' => 0, 'title' => 'Outside', 'doktype' => 1, 'perms_userid' => 1, 'perms_groupid' => 1, 'perms_user' => 31, 'perms_group' => 27]);
        $connection->insert('pages', ['uid' => 61, 'pid' => 1, 'title' => 'Secret', 'doktype' => 1, 'perms_userid' => 1, 'perms_groupid' => 1, 'perms_user' => 31, 'perms_group' => 0]);
        $connection->executeStatement("UPDATE be_groups SET groupMods = groupMods || ',media_management'");
    }

    protected function observedTables(): array
    {
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('sys_be_shortcuts');
        $tables = parent::observedTables();
        // the logger of PHP, which the Rust port does not have, also writes to this table
        $tables['sys_log'] = array_values(array_filter($tables['sys_log'], static fn(array $entry): bool => $entry['component'] === ''));
        $tables['sys_be_shortcuts'] = $connection->executeQuery('SELECT * FROM sys_be_shortcuts ORDER BY uid')->fetchAllAssociative();
        $tables['sys_be_shortcuts_group'] = $connection->executeQuery('SELECT label, uuid, userid, sorting FROM sys_be_shortcuts_group ORDER BY label, uuid')->fetchAllAssociative();
        return $tables;
    }

    public static function scenarios(): \Generator
    {
        $https = 'https://localhost';
        $headers = ['headers' => ['Referer' => $https . '/typo3/main']];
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
            ['GET', $https . '/typo3/main?token={token:/typo3/main}', ['headers' => ['Referer' => $https . '/typo3/login']]],
        ];
        $list = ['GET', $https . '/typo3/ajax/bookmark/list?token={token:/typo3/ajax/bookmark/list}', $headers];
        $post = static fn(string $action, array $body): array => [
            'POST',
            $https . '/typo3/ajax/bookmark/' . $action . '?token={token:/typo3/ajax/bookmark/' . $action . '}',
            $headers + ['body' => $body],
        ];
        $groups = "options.bookmarkGroups {\n1 =\n2 = Two\n3 = LLL:EXT:core/Resources/Private/Language/locallang_general.xlf:LGL.header\n100 = Reserved\n0 = Zero\n-4 = Negative\n}";
        foreach (['admin' => 0, 'editor' => 32] as $user => $offset) {
            $other = $offset === 0 ? 32 : 0;
            $own = $offset === 0 ? self::OWN : '0000000-0000-5000-8000-00000000000a1';
            $second = $offset === 0 ? self::SECOND : '0000000-0000-5000-8000-00000000000a2';
            yield $user => [[
                ...$start($user),
                $list,
                $post('create', ['routeIdentifier' => 'records', 'arguments' => '{"id":1}', 'displayName' => 'Created <b>']),
                $post('create', ['routeIdentifier' => 'records', 'arguments' => '{"id":1}', 'displayName' => 'Again']),
                $post('create', ['routeIdentifier' => 'web_layout']),
                $post('create', ['routeIdentifier' => 'system_log', 'arguments' => '[]', 'displayName' => '0']),
                $post('create', ['routeIdentifier' => 'unknown', 'arguments' => '{}']),
                $post('create', ['routeIdentifier' => 'records', 'arguments' => '{id']),
                $post('create', ['arguments' => '{}']),
                $post('update', ['bookmarkId' => $offset + 1, 'bookmarkTitle' => ' Changed ', 'bookmarkGroup' => '2']),
                $post('update', ['bookmarkId' => $offset + 1, 'bookmarkTitle' => '', 'bookmarkGroup' => $own]),
                $post('update', ['bookmarkId' => $offset + 1, 'bookmarkTitle' => 'Other group', 'bookmarkGroup' => self::OTHER]),
                $post('update', ['bookmarkId' => $offset + 1, 'bookmarkTitle' => 'Global', 'bookmarkGroup' => '-2']),
                $post('update', ['bookmarkId' => $offset + 1, 'bookmarkTitle' => 'Default']),
                $post('update', ['bookmarkId' => $other + 1, 'bookmarkTitle' => 'Taken']),
                $post('update', ['bookmarkId' => $offset + 27, 'bookmarkTitle' => 'Own global', 'bookmarkGroup' => '-100']),
                $post('update', ['bookmarkId' => 101, 'bookmarkTitle' => 'Global of others', 'bookmarkGroup' => '-2']),
                $post('update', ['bookmarkId' => $offset + 25, 'bookmarkTitle' => 'Not shown']),
                $post('update', ['bookmarkId' => 90, 'bookmarkTitle' => 'Without a page']),
                $post('update', ['bookmarkId' => 999, 'bookmarkTitle' => 'Missing']),
                $post('update', ['bookmarkTitle' => 'Without id']),
                $post('delete', ['bookmarkId' => $offset + 2]),
                $post('delete', ['bookmarkId' => $offset + 2]),
                $post('delete', ['bookmarkId' => $other + 3]),
                $post('delete', ['bookmarkId' => $other + 27]),
                $post('delete', ['bookmarkId' => $offset + 28]),
                $post('delete', []),
                $post('reorder', ['bookmarkIds' => [$offset + 5, $other + 5, 999, $offset + 4, $offset + 29, $offset + 3]]),
                $post('reorder', ['bookmarkIds' => 'text']),
                $post('reorder', []),
                $post('move', ['bookmarkIds' => [$offset + 5, $other + 5, 101], 'groupId' => $second]),
                $post('move', ['bookmarkIds' => [$offset + 6], 'groupId' => self::OTHER]),
                $post('move', ['bookmarkIds' => [$offset + 6], 'groupId' => 'missing']),
                $post('move', ['bookmarkIds' => [$offset + 6, $offset + 7], 'groupId' => '-100']),
                $post('move', ['bookmarkIds' => [$offset + 5], 'groupId' => '3']),
                $post('move', ['bookmarkIds' => [$other + 5], 'groupId' => '3']),
                $post('move', ['bookmarkIds' => [$offset + 8]]),
                $post('move', ['groupId' => '3']),
                $post('delete-multiple', ['bookmarkIds' => [$offset + 9, $other + 9, $other + 30, 999]]),
                $post('delete-multiple', []),
                $post('group/create', ['label' => ' New <b> ']),
                $post('group/create', ['label' => ' ']),
                $post('group/update', ['uuid' => $own, 'label' => 'Renamed']),
                $post('group/update', ['uuid' => self::OTHER, 'label' => 'Renamed']),
                $post('group/update', ['uuid' => $own, 'label' => '']),
                $post('group/update', ['label' => 'Renamed']),
                $post('group/reorder', ['uuids' => [$own, $second]]),
                $post('group/reorder', ['uuids' => [$second, self::OTHER]]),
                $post('group/reorder', []),
                $post('move', ['bookmarkIds' => [$offset + 10, $offset + 11], 'groupId' => $second]),
                $post('group/delete', ['uuid' => $second]),
                $post('group/delete', ['uuid' => $second]),
                $post('group/delete', ['uuid' => self::OTHER]),
                $post('group/delete', []),
                $list,
            ], [$user => $groups]];
        }
        yield 'without bookmarks' => [[
            ...$start('editor'),
            $list,
            $post('create', ['routeIdentifier' => 'records', 'arguments' => '{"id":1}']),
        ], ['editor' => 'options.enableBookmarks = 0']];
    }
}
