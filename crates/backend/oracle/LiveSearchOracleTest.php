<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Utility\GeneralUtility;

require_once __DIR__ . '/BackendModulesOracleTest.php';
require_once __DIR__ . '/Extensions/rust_oracle_search/Classes/Listeners.php';

/**
 * Records the live search of the toolbar for an administrator and for editors with few rights,
 * whose searches would find records, files and modules they must not see.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/LiveSearchOracleTest.php
 */
class LiveSearchOracleTest extends BackendModulesOracleTest
{
    protected const FIXTURE = 'live-search.json';

    protected array $coreExtensionsToLoad = ['fluid_styled_content', 'filelist', 'info', 'belog', 'beuser', 'tstemplate'];

    protected array $configurationToUseInTestInstance = [
        'SYS' => ['sitename' => 'Rust search', 'livesearch' => ['page' => 'pages', 'content' => 'tt_content', 'user' => 'be_users', 'empty' => '']],
        'GFX' => ['processor_enabled' => false],
    ];

    private const SEARCH_FILES = [
        'fileadmin/shared/needle.txt' => "Shared\n",
        'fileadmin/shared/sub/needle deep.txt' => "Deep\n",
        'fileadmin/shared/needle.svg' => '<svg xmlns="http://www.w3.org/2000/svg" width="300" height="200"/>',
        'fileadmin/secret/needle secret.txt' => "Secret\n",
        'fileadmin/shared-not/needle sibling.txt' => "Sibling\n",
    ];

    protected function setUp(): void
    {
        parent::setUp();
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('pages');
        foreach (self::SEARCH_FILES as $file => $content) {
            GeneralUtility::mkdir_deep(dirname($this->instancePath . '/' . $file));
            file_put_contents($this->instancePath . '/' . $file, $content);
            touch($this->instancePath . '/' . $file, 1700000000);
        }
        $flex = '<?xml version="1.0" encoding="utf-8" standalone="yes" ?><T3FlexForms><data><sheet index="sDEF"><language index="lDEF"><field index="basePath"><value index="vDEF">fileadmin/</value></field><field index="pathType"><value index="vDEF">relative</value></field><field index="caseSensitive"><value index="vDEF">1</value></field></language></sheet></data></T3FlexForms>';
        $connection->insert('sys_file_storage', ['uid' => 1, 'pid' => 0, 'name' => 'fileadmin', 'driver' => 'Local', 'configuration' => $flex, 'is_default' => 1, 'is_browsable' => 1, 'is_public' => 1, 'is_writable' => 1, 'is_online' => 1]);
        $uid = 0;
        foreach ([...array_keys(self::SEARCH_FILES), 'fileadmin/shared/needle missing.txt', 'fileadmin/gone/needle gone.txt'] as $file) {
            $identifier = substr($file, strlen('fileadmin'));
            $extension = pathinfo($file, PATHINFO_EXTENSION);
            $connection->insert('sys_file', [
                'uid' => ++$uid, 'pid' => 0, 'storage' => 1, 'type' => $extension === 'svg' ? 2 : 1, 'identifier' => $identifier,
                'identifier_hash' => sha1($identifier), 'folder_hash' => sha1(rtrim(dirname($identifier), '/') . '/'), 'extension' => $extension,
                'mime_type' => $extension === 'svg' ? 'image/svg+xml' : 'text/plain', 'name' => basename($file), 'sha1' => sha1(self::SEARCH_FILES[$file] ?? ''),
                'size' => strlen(self::SEARCH_FILES[$file] ?? ''), 'creation_date' => 1700000000, 'modification_date' => 1700000000, 'last_indexed' => 1700000000,
                'missing' => (int)str_contains($file, 'missing'),
            ]);
            $connection->insert('sys_file_metadata', ['uid' => $uid, 'pid' => 0, 'file' => $uid, 'title' => $uid === 2 ? 'Haystack' : '']);
        }
        $connection->insert('sys_filemounts', ['uid' => 1, 'pid' => 0, 'title' => 'Shared', 'identifier' => '1:/shared/']);
        $connection->insert('sys_filemounts', ['uid' => 2, 'pid' => 0, 'title' => 'Read only', 'identifier' => '1:/shared/', 'read_only' => 1]);

        $page = ['doktype' => 1, 'perms_userid' => 1, 'perms_groupid' => 1, 'perms_user' => 31, 'perms_group' => 27, 'tstamp' => 1700000000, 'crdate' => 1700000000];
        foreach ([
            [60, 1, 'Needle page', []],
            [61, 1, 'Needle hidden page', ['hidden' => 1]],
            [62, 1, 'Needle deleted page', ['deleted' => 1]],
            [63, 1, 'Needle secret page', ['perms_group' => 0]],
            [64, 63, 'Needle below secret page', []],
            [65, 0, 'Needle root outside', []],
            [66, 65, 'Needle outside', []],
            [67, 1, 'Needle Ansicht', ['sys_language_uid' => 1, 'l10n_parent' => 60, 'l10n_source' => 60]],
            [68, 1, 'Needle read only page', ['perms_group' => 1]],
            [69, 1, 'Needle folder', ['doktype' => 254]],
            [70, 1, '100% under_score', ['nav_title' => 'Größe ÄÖ']],
        ] as [$uid, $pid, $title, $more]) {
            $connection->insert('pages', $more + ['uid' => $uid, 'pid' => $pid, 'title' => $title, 'slug' => '/needle-' . $uid] + $page);
        }
        $content = 300;
        foreach ([60, 61, 62, 63, 64, 65, 66, 68, 69, 0] as $pid) {
            $connection->insert('tt_content', ['uid' => ++$content, 'pid' => $pid, 'CType' => 'text', 'header' => 'Needle content on ' . $pid, 'tstamp' => 1700000000, 'crdate' => 1700000000]);
        }
        foreach ([
            ['header' => 'Needle hidden content', 'hidden' => 1],
            ['header' => 'Needle deleted content', 'deleted' => 1],
            ['header' => 'Needle Inhalt', 'sys_language_uid' => 1, 'l18n_parent' => 301],
            ['header' => 'Needle contenu', 'sys_language_uid' => 2, 'l18n_parent' => 301],
            ['header' => 'Needle everywhere', 'sys_language_uid' => -1],
            ['header' => 'Body', 'bodytext' => 'needle in the text'],
            ['header' => 'Header type', 'CType' => 'header', 'bodytext' => 'needle not shown by this type'],
            ['header' => 'Needle ' . str_repeat('long ', 20)],
            ['header' => 'Needle <b>"quoted"</b>'],
            ['header' => 'Needle locked', 'editlock' => 1],
        ] as $row) {
            $connection->insert('tt_content', $row + ['uid' => ++$content, 'pid' => 60, 'CType' => 'text', 'tstamp' => 1700000000, 'crdate' => 1700000000]);
        }
        for ($index = 0; $index < 70; $index++) {
            $connection->insert('tt_content', ['uid' => 1000 + $index, 'pid' => $index % 2 === 0 ? 60 : 66, 'CType' => 'text', 'header' => 'Straw ' . $index, 'tstamp' => 1700000000, 'crdate' => 1700000000]);
        }
        $connection->insert('sys_category', ['uid' => 300, 'pid' => 60, 'title' => 'Needle category', 'tstamp' => 1700000000, 'crdate' => 1700000000]);
        $connection->insert('sys_template', ['uid' => 300, 'pid' => 60, 'title' => 'Needle template']);
        foreach ([[], ['disable' => 1], ['starttime' => self::timeOfTheSystem(4000000000)], ['endtime' => 1600000000], ['endtime' => self::timeOfTheSystem(4000000000)], ['starttime' => 1600000000]] as $index => $row) {
            $connection->insert('be_users', $row + ['uid' => 300 + $index, 'pid' => 0, 'username' => 'needle ' . (key($row) ?? 'active') . $index]);
        }
        $connection->insert('be_groups', ['uid' => 300, 'pid' => 0, 'title' => 'Needle group']);
        $connection->insert('fe_users', ['uid' => 300, 'pid' => 60, 'username' => 'needle user', 'password' => 'none']);
        $connection->insert('sys_file_reference', ['uid' => 300, 'pid' => 60, 'title' => 'Needle reference']);
    }

    protected function environment(): array
    {
        $environment = parent::environment();
        $environment['files'] += self::SEARCH_FILES;
        $environment['mtime'] = 1700000000;
        return $environment;
    }

    protected function observedTables(): array
    {
        $tables = parent::observedTables();
        // the logger of PHP, which the Rust port does not have, also writes to this table
        $tables['sys_log'] = array_values(array_filter($tables['sys_log'], static fn(array $entry): bool => $entry['component'] === ''));
        return $tables;
    }

    protected static function start(string $username, array $sql = []): array
    {
        $https = 'https://localhost';
        return [
            ['GET', $https . '/typo3/login', ['compare' => false, 'sql' => $sql]],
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
    }

    protected static function search(array|string $parameters, string $route = 'search', array $sql = []): array
    {
        $parameters = is_string($parameters) ? ['query' => $parameters] : $parameters;
        return [
            'GET',
            'https://localhost/typo3/ajax/livesearch/' . $route . '?token={token:/typo3/ajax/livesearch/' . $route . '}&' . http_build_query($parameters),
            ['headers' => ['Referer' => 'https://localhost/typo3/main']] + ($sql !== [] ? ['sql' => $sql] : []),
        ];
    }

    protected const PAGES = 'TYPO3\\CMS\\Backend\\Search\\LiveSearch\\PageRecordProvider';
    protected const RECORDS = 'TYPO3\\CMS\\Backend\\Search\\LiveSearch\\DatabaseRecordProvider';
    protected const FILES_PROVIDER = 'TYPO3\\CMS\\Filelist\\Search\\LiveSearch\\FileProvider';
    protected const MODULES = 'TYPO3\\CMS\\Backend\\Search\\LiveSearch\\BackendModuleProvider';

    public static function scenarios(): \Generator
    {
        $in = static fn(string $provider, string $query, array $more = []): array => self::search(['query' => $query, 'searchProviders' => [$provider]] + $more);
        $all = [
            $in(self::PAGES, 'needle'),
            $in(self::PAGES, 'NEEDLE Ans'),
            $in(self::PAGES, '60'),
            $in(self::PAGES, '#60'),
            $in(self::PAGES, '#page:needle'),
            $in(self::PAGES, '#content:needle'),
            $in(self::PAGES, '100%'),
            $in(self::PAGES, 'r_s'),
            $in(self::PAGES, 'größe'),
            $in(self::PAGES, 'Größe Ä'),
            $in(self::PAGES, 'nothing'),
            $in(self::PAGES, "'"),
            $in(self::PAGES, 'https://localhost/needle-60'),
            $in(self::PAGES, 'https://localhost/needle-61'),
            $in(self::PAGES, 'https://localhost/needle-63'),
            $in(self::PAGES, 'https://localhost/needle-60?id=63'),
            $in(self::PAGES, 'https://localhost/needle-62'),
            $in(self::PAGES, 'https://localhost/de/needle-67'),
            $in(self::PAGES, 'http://localhost/needle-60'),
            $in(self::PAGES, 'https://elsewhere.example.org/needle-60'),
            $in(self::PAGES, 'https://'),
            $in(self::RECORDS, 'https://localhost/needle-60'),
            $in(self::RECORDS, 'needle'),
            $in(self::RECORDS, 'needle', ['offset' => 20]),
            $in(self::RECORDS, 'needle', ['offset' => 40]),
            $in(self::RECORDS, '#content:needle'),
            $in(self::RECORDS, '#content:needle', ['offset' => 20]),
            $in(self::RECORDS, '#user:editor'),
            $in(self::RECORDS, '#user:admin'),
            $in(self::RECORDS, '#user:needle'),
            $in(self::RECORDS, '#empty:needle'),
            $in(self::RECORDS, '#unknown:needle'),
            $in(self::RECORDS, '#60'),
            $in(self::RECORDS, '301'),
            $in(self::RECORDS, '1700000000'),
            $in(self::RECORDS, 'not shown by'),
            $in(self::FILES_PROVIDER, 'needle'),
            $in(self::FILES_PROVIDER, 'haystack'),
            $in(self::FILES_PROVIDER, 'needle secret'),
            $in(self::FILES_PROVIDER, 'needle', ['offset' => 1, 'limit' => 2]),
            $in(self::MODULES, 'e'),
            $in(self::MODULES, 'E', ['offset' => 2, 'limit' => 3]),
            $in(self::MODULES, 'user'),
            $in(self::MODULES, 'nothing'),
        ];
        yield 'admin' => [[
            ...self::start('admin'),
            ...$all,
            self::search('needle'),
            self::search(['query' => 'needle', 'offset' => 20]),
            self::search(['query' => 'needle', 'offset' => 40]),
            self::search(['query' => 'straw']),
            self::search(['query' => 'straw', 'offset' => 60]),
            self::search(['query' => 'straw', 'offset' => 80]),
            self::search(['query' => 'straw', 'limit' => 5]),
            self::search(['query' => 'straw', 'limit' => 5, 'offset' => 5]),
            self::search(['query' => 'straw', 'limit' => 0]),
            self::search(['query' => 'straw', 'limit' => -5]),
            self::search(['query' => 'straw', 'offset' => -5]),
            self::search(['query' => 'straw', 'searchProviders' => ['unknown']]),
            self::search(['query' => 'straw', 'searchProviders' => 'text']),
            self::search(['query' => ['straw']]),
            self::search(['query' => '']),
            self::search([]),
            self::search([], 'form'),
        ]];
        // The hint is random, so each scenario has only one form
        yield 'form with options' => [[
            ...self::start('admin'),
            self::search(['query' => '"<b>', 'offset' => 7, 'pageId' => 60, 'searchProviders' => [self::PAGES, self::MODULES]], 'form'),
        ]];
        yield 'admin with user TSconfig' => [[
            ...self::start('admin'),
            $in(self::PAGES, 'needle page'),
            $in(self::RECORDS, '#content:needle locked'),
            $in(self::RECORDS, 'needle category'),
        ], ['admin' => "options.liveSearch.actions.default = list\noptions.liveSearch.actions.tt_content.default = preview\noptions.liveSearch.actions.sys_category.default = unknown"]];
        yield 'admin with an unknown action' => [[
            ...self::start('admin'),
            $in(self::PAGES, 'needle page'),
        ], ['admin' => "options.liveSearch.actions.default = list\noptions.liveSearch.actions.pages.default = unknown"]];

        $rights = static fn(string $set): array => ['UPDATE be_groups SET ' . $set . ' WHERE uid = 1'];
        $few = "file_mountpoints = '1', file_permissions = 'readFolder,readFile'";
        yield 'editor' => [[
            ...self::start('editor', $rights($few)),
            ...$all,
            self::search('needle'),
            self::search(['query' => 'straw', 'offset' => 20]),
            self::search([], 'form'),
        ]];
        foreach ([
            'one table' => "tables_select = 'tt_content', tables_modify = ''",
            'only changing' => "tables_select = '', tables_modify = 'tt_content'",
            'no table' => "tables_select = '', tables_modify = ''",
            'one language' => "allowed_languages = '1'",
            'another mount' => "db_mountpoints = '65'",
            'no mount' => "db_mountpoints = ''",
            'no file mount' => "file_mountpoints = ''",
            'metadata' => "file_permissions = 'readFolder,readFile,writeFile', tables_modify = tables_modify || ',sys_file_metadata', tables_select = tables_select || ',sys_file_metadata'",
            'no module' => "groupMods = ''",
            'read only file mount' => "file_mountpoints = '2'",
        ] as $name => $set) {
            yield 'editor with ' . $name => [[
                ...self::start('editor', [...$rights($few), ...$rights($set), 'UPDATE be_users SET db_mountpoints = NULL, file_mountpoints = NULL, userMods = NULL WHERE uid = 2']),
                $in(self::PAGES, 'needle'),
                $in(self::RECORDS, 'needle'),
                $in(self::RECORDS, 'needle', ['offset' => 20]),
                $in(self::FILES_PROVIDER, 'needle'),
                $in(self::MODULES, 'e'),
            ]];
        }
    }
}
