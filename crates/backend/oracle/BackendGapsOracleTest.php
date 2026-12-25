<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Utility\GeneralUtility;

require_once __DIR__ . '/BackendModulesOracleTest.php';
require_once __DIR__ . '/SudoModeRecording.php';

/**
 * Records smaller parts of the backend: forms of file storages, country fields, forms of only the
 * slug of a page, the route for thumbnails, and links in the news of the login screen.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/BackendGapsOracleTest.php
 */
final class BackendGapsOracleTest extends BackendModulesOracleTest
{
    protected const FIXTURE = 'backend-gaps.json';

    protected array $coreExtensionsToLoad = ['fluid_styled_content', 'filelist', 'info', 'belog', 'beuser', 'tstemplate'];

    protected array $testExtensionsToLoad = ['crates/backend/oracle/Extensions/rust_oracle_country'];

    private const IMAGES = 'typo3/sysext/core/Tests/Functional/Imaging/Fixtures/';

    private const GAP_FILES = [
        'fileadmin/image.jpg' => '@' . self::IMAGES . 'file.jpg',
        'fileadmin/notes.txt' => "Notes\n",
        'fileadmin/secret/image.jpg' => '@' . self::IMAGES . 'file.jpg',
        'fileadmin/shared/image.jpg' => '@' . self::IMAGES . 'file.jpg',
    ];

    protected array $configurationToUseInTestInstance = [
        'SYS' => ['sitename' => 'Rust gaps'],
        'GFX' => ['processor_enabled' => false],
    ];

    protected function setUp(): void
    {
        parent::setUp();
        foreach (self::GAP_FILES as $file => $content) {
            GeneralUtility::mkdir_deep(dirname($this->instancePath . '/' . $file));
            if (str_starts_with($content, '@')) {
                $content = file_get_contents(ORIGINAL_ROOT . substr($content, 1));
            }
            file_put_contents($this->instancePath . '/' . $file, $content);
            touch($this->instancePath . '/' . $file, 1700000000);
        }
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('pages');
        $configuration = static fn(string $path, string $type): string => '<?xml version="1.0" encoding="utf-8" standalone="yes" ?><T3FlexForms><data><sheet index="sDEF"><language index="lDEF"><field index="basePath"><value index="vDEF">' . $path . '</value></field><field index="pathType"><value index="vDEF">' . $type . '</value></field><field index="caseSensitive"><value index="vDEF">1</value></field></language></sheet></data></T3FlexForms>';
        foreach ([
            [1, 'fileadmin', $configuration('fileadmin/', 'relative'), 1],
            [2, 'Outside', $configuration('/usr/', 'absolute'), 1],
            [3, 'Not public', $configuration('fileadmin/', 'relative'), 0],
        ] as [$uid, $name, $flex, $public]) {
            $connection->insert('sys_file_storage', ['uid' => $uid, 'pid' => 0, 'name' => $name, 'driver' => 'Local', 'configuration' => $flex, 'is_default' => (int)($uid === 1), 'is_browsable' => 1, 'is_public' => $public, 'is_writable' => 1, 'is_online' => 1]);
        }
        $connection->insert('sys_filemounts', ['uid' => 1, 'pid' => 0, 'title' => 'Shared', 'identifier' => '1:/shared/']);
        $connection->executeStatement("UPDATE be_users SET file_mountpoints = '1', file_permissions = 'readFolder,readFile' WHERE username = 'editor'");
        $connection->executeStatement("UPDATE be_groups SET file_mountpoints = '1', file_permissions = 'readFolder,readFile'");
        foreach ([['uid' => 1, 'plain' => 'DE', 'localized' => 'AT', 'official' => 'XX', 'iso2' => 'CH', 'iso3' => 'FR', 'name' => 'US'], ['uid' => 2, 'plain' => 'XX', 'localized' => 'YY'], ['uid' => 3]] as $row) {
            $connection->insert('tx_rustoracle_country', $row + ['pid' => 1]);
        }
        foreach ([10, 11, 12] as $uid) {
            $connection->insert('fe_groups', ['uid' => $uid, 'pid' => 2, 'title' => 'Group ' . $uid]);
        }
        $connection->insert('fe_users', ['uid' => 1, 'pid' => 2, 'username' => 'member', 'password' => 'none', 'usergroup' => '10']);
        $connection->update('pages', ['nav_title' => 'Navigation <b>', 'subtitle' => 'Sub'], ['uid' => 2]);
    }

    protected function environment(): array
    {
        $environment = parent::environment();
        $environment['files'] += self::GAP_FILES;
        $environment['mtime'] = 1700000000;
        $environment['uniqueIds'] = true;
        return $environment;
    }

    protected function observedTables(): array
    {
        $tables = SudoModeRecording::sessions(parent::observedTables());
        // the logger of PHP, which the Rust port does not have, also writes to this table
        $tables['sys_log'] = array_values(array_filter($tables['sys_log'], static fn(array $entry): bool => $entry['component'] === ''));
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('pages');
        $tables['fe_users'] = $connection->executeQuery('SELECT uid, usergroup FROM fe_users')->fetchAllAssociative();
        $tables['pages'] = $connection->executeQuery('SELECT uid, content_from_pid FROM pages ORDER BY uid')->fetchAllAssociative();
        return $tables;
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
        $edit = static fn(string $query, array $sql = [], string $route = 'record/edit'): array => [
            'GET',
            $https . '/typo3/' . $route . '?token={token:/typo3/' . $route . '}&' . $query,
            ['headers' => ['Referer' => $https . '/typo3/main']] + ($sql !== [] ? ['sql' => $sql] : []),
        ];
        $country = static fn(int $uid, string $command = 'edit'): string => 'edit%5Btx_rustoracle_country%5D%5B' . $uid . '%5D=' . $command;

        yield 'storages' => [[
            ...$start('admin'),
            $edit('edit%5Bsys_file_storage%5D%5B1%5D=edit'),
            $edit('edit%5Bsys_file_storage%5D%5B2%5D=edit'),
            $edit('edit%5Bsys_file_storage%5D%5B3%5D=edit'),
            $edit('edit%5Bsys_file_storage%5D%5B0%5D=new'),
        ], [], ['BE' => ['lockRootPath' => ['/usr/']]]];
        yield 'countries' => [[
            ...$start('admin'),
            $edit($country(1)),
            $edit($country(2)),
            $edit($country(3)),
            $edit($country(1, 'new')),
            $edit($country(2), [], 'record/edit/contextual'),
            // the names in the list
            $edit('id=1&table=tx_rustoracle_country', [], 'module/content/records'),
        ]];
        yield 'countries with TSconfig' => [[
            ...$start('admin'),
            $edit($country(1)),
        ], ['admin' => 'page.TCEFORM.tx_rustoracle_country {
              plain.addItems.XX = Nowhere
              plain.addItems.XX.icon = actions-question
              localized.altLabels.CH = Schweiz <b>
              localized.config.readOnly = 1
              official.disabled = 1
              iso3.removeItems = US,DE
              name.keepItems = DE,AT,CH
            }']];
        foreach (['admin', 'editor'] as $user) {
            yield $user . ' slug' => [[
                ...$start($user),
                $edit('edit%5Bpages%5D%5B2%5D=edit&columnsOnly%5Bpages%5D%5B0%5D=slug'),
                $edit('edit%5Bpages%5D%5B2%5D=edit&columnsOnly%5Bpages%5D%5B0%5D=slug&columnsOnly%5Bpages%5D%5B1%5D=title'),
                $edit('edit%5Bpages%5D%5B2%5D=edit&columnsOnly%5Bpages%5D=slug,nav_title,unknown'),
                $edit('edit%5Bpages%5D%5B2%5D=edit&columnsOnly%5Bpages%5D%5B0%5D=slug', [], 'record/edit/contextual'),
            ]];
        }
        $thumbnail = static fn(string $query): array => $edit($query, [], 'resource/request-thumbnail');
        foreach (['admin', 'editor'] as $user) {
            yield $user . ' thumbnails' => [[
                ...$start($user),
                $thumbnail(''),
                $thumbnail('identifier=1%3A%2Fimage.jpg'),
                $thumbnail('identifier=1%3A%2Fshared%2Fimage.jpg'),
                $thumbnail('identifier=1%3A%2Fshared%2Fimage.jpg&size=large&keepAspectRatio=1'),
                $thumbnail('identifier=1%3A%2Fsecret%2Fimage.jpg&size=medium'),
                $thumbnail('identifier=1%3A%2Fnotes.txt'),
                $thumbnail('identifier=1%3A%2Fshared%2F'),
                $thumbnail('identifier=1%3A%2Fmissing.jpg'),
                $thumbnail('identifier=9%3A%2Fimage.jpg'),
                $thumbnail('identifier=text'),
            ]];
        }
        $steps = [];
        foreach ([
            'record/info',
            'wizard/record/browse',
            'record/edit/contextual',
            'ajax/file/reference/details',
            'ajax/record/inline/details',
            'ajax/record/inline/synchronizelocalize',
            'ajax/record/flex/containeradd',
            'ajax/record/tree/fetchData',
            'ajax/page/tree/setTemporaryMountPoint',
            'ajax/icons',
            'ajax/show/columns/selector',
            'ajax/code-editor/codecompletion/load-templates',
            'ajax/wizard/config',
            'ajax/users/access/permissions',
            'module/site/configuration/detail',
            'module/site/configuration/edit',
            'module/site/configuration/editSettings',
        ] as $route) {
            $steps[] = $edit('', [], $route);
        }
        yield 'routes without parameters' => [[
            ...$start('admin'),
            // the tokens of the routes
            $edit('edit%5Bpages%5D%5B2%5D=edit&columnsOnly%5Bpages%5D%5B0%5D=content_from_pid'),
            $edit('', [], 'module/site/configuration'),
            ...$steps,
        ]];
        $control = static fn(string $route, array $parameters, array $further = []): array => $edit(http_build_query(['P' => $parameters] + $further), [], 'wizard/' . $route);
        $add = static fn(string $setValue, array $further = [], int|string $uid = 1, string $table = 'fe_users', string $field = 'usergroup', string $foreignTable = 'fe_groups'): array => $control('add', ['params' => ['table' => $foreignTable, 'pid' => 2, 'setValue' => $setValue], 'table' => $table, 'field' => $field, 'uid' => $uid, 'flexFormPath' => '', 'returnUrl' => '/typo3/record/edit?a=b'], $further);
        $added = static fn(int $uid, string $command = 'edit', string $table = 'fe_groups'): array => ['returnEditConf' => '{"' . $table . '":{"' . $uid . '":"' . $command . '"}}'];
        yield 'field controls' => [[
            ...$start('admin'),
            // the tokens of the routes of the controls
            $edit('edit%5Bbe_users%5D%5B2%5D=edit&columnsOnly%5Bbe_users%5D%5B0%5D=usergroup'),
            $control('list', ['params' => ['table' => 'be_groups', 'pid' => 0], 'table' => 'be_users', 'field' => 'usergroup', 'uid' => 2, 'returnUrl' => '/typo3/record/edit?a=b']),
            $control('list', ['params' => ['table' => 'be_groups', 'pid' => 3], 'table' => 'be_users', 'field' => 'usergroup', 'uid' => 2]),
            $control('list', ['params' => ['table' => 'be_groups', 'pid' => 3], 'table' => 'be_users', 'field' => 'usergroup', 'uid' => 2, 'returnUrl' => '/typo3/record/edit?a=b'], ['id' => 5]),
            $control('list', ['params' => ['table' => 'be_groups', 'pid' => 3], 'table' => 'be_users', 'field' => 'usergroup', 'uid' => 2, 'returnUrl' => '//example.org/'], ['id' => 5]),
            $control('edit', [], ['doClose' => 1]),
            $control('edit', ['table' => 'be_users', 'field' => 'usergroup', 'currentSelectedValues' => '1,2']),
            $control('edit', ['table' => 'be_users', 'field' => 'usergroup']),
            $control('edit', ['table' => 'be_users', 'field' => 'file_mountpoints', 'currentValue' => 1]),
            $control('edit', ['table' => 'be_groups', 'field' => 'db_mountpoints', 'currentSelectedValues' => '1,pages_2']),
            $control('edit', ['table' => 'tt_content', 'field' => 'l18n_parent', 'currentValue' => 5]),
            $control('edit', ['table' => 'tt_content', 'field' => 'l18n_parent', 'currentValue' => 0]),
            $control('edit', ['table' => 'tt_content', 'field' => 'header', 'currentValue' => 5]),
            $control('edit', ['table' => 'unknown', 'field' => 'header']),
            $control('edit', ['table' => 'tt_content', 'field' => 'unknown']),
            $add('append'),
            $add('append', $added(11), 'NEW1'),
            $add('append', $added(11, 'new')),
            $add('append', ['returnEditConf' => '[]']),
            $add('', $added(11)),
            $add('append', $added(11)),
            $add('prepend', $added(12)),
            $add('set', $added(11)),
            $add('append', $added(1, 'edit', 'pages'), 2, 'pages', 'content_from_pid', 'pages'),
            $add('prepend', $added(2, 'edit', 'pages'), 2, 'pages', 'content_from_pid', 'pages'),
            // needs the password again
            $add('set', $added(1, 'edit', 'be_groups'), 1, 'be_users', 'usergroup', 'be_groups'),
        ]];
        $link = static fn(array $body): array => ['POST', $https . '/typo3/ajax/link/resource?token={token:/typo3/ajax/link/resource}', ['headers' => ['Referer' => $https . '/typo3/main'], 'body' => $body]];
        foreach (['admin', 'editor'] as $user) {
            yield $user . ' links to resources' => [[
                ...$start($user),
                $link(['identifier' => '1:/shared/image.jpg']),
                $link(['identifier' => '1:/shared/']),
                $link(['identifier' => '1:/secret/image.jpg']),
                $link(['identifier' => '1:/secret/']),
                $link(['identifier' => '0:/fileadmin/image.jpg']),
                $link(['identifier' => '1:/missing.jpg']),
                $link(['identifier' => 'text']),
                $link(['other' => '']),
            ]];
        }
        $gather = static fn(string $query): array => $edit($query, [], 'ajax/resource/gather');
        foreach (['admin', 'editor'] as $user) {
            yield $user . ' resource information' => [[
                ...$start($user),
                $gather('identifier=1%3A%2Fshared%2Fimage.jpg'),
                $edit('identifier=1%3A%2Fshared%2Fimage.jpg', ["UPDATE be_groups SET groupMods = groupMods || ',media_management'"], 'ajax/resource/gather'),
                $gather('identifier=1%3A%2Fshared%2F'),
                $gather('identifier=1%3A%2Fsecret%2Fimage.jpg'),
                $gather('identifier=text'),
            ]];
        }
        $news = static fn(int $uid, string $title, string $content): string => "INSERT INTO sys_news (uid, pid, title, content, crdate, tstamp) VALUES ($uid, 0, '$title', '" . str_replace("'", "''", $content) . "', " . (1700000000 + $uid) . ', 1700000000)';
        yield 'news' => [[
            ['GET', $https . '/typo3/login', ['sql' => [$news(1, 'First <b>', '<p>Text with <b>bold</b> and <script>alert(1)</script> &amp; more</p>')]]],
            ['GET', $https . '/typo3/login', ['sql' => [
                $news(2, 'Links', '<p><a href="https://typo3.org/?a=b&amp;c=d" target="_blank" title="x">extern</a> <a href="mailto:a@example.org">mail</a> <a href="tel:+49123">phone</a> <a href="t3://page?uid=2">page <i>two</i></a> <a href="t3://page?uid=9999">gone <i>page</i></a> <a href="/relative">relative</a> <a href="#anchor">anchor</a> <a name="x">name</a> <a href="javascript:alert(1)">script</a> <a href="t3://file?uid=77">file</a></p>'),
                $news(3, 'Broken', 'Unclosed <a href="https://example.org">link <p>and paragraph'),
                $news(4, 'Hidden', 'Hidden'),
                'UPDATE sys_news SET hidden = 1 WHERE uid = 4',
            ]]],
        ]];
    }
}
