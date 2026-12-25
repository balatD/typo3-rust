<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Utility\GeneralUtility;

require_once __DIR__ . '/BackendModulesOracleTest.php';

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
            [2, 'Outside', $configuration('/var/', 'absolute'), 1],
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
        $tables = parent::observedTables();
        // the logger of PHP, which the Rust port does not have, also writes to this table
        $tables['sys_log'] = array_values(array_filter($tables['sys_log'], static fn(array $entry): bool => $entry['component'] === ''));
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
        ]];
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
