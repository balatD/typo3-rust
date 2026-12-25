<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

use TYPO3\CMS\Core\Cache\Backend\Typo3DatabaseBackend;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Crypto\PasswordHashing\PasswordHashFactory;
use TYPO3\CMS\Core\Database\Connection;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Http\UploadedFile;
use TYPO3\CMS\Core\Utility\GeneralUtility;

require_once __DIR__ . '/BackendModulesOracleTest.php';
require_once __DIR__ . '/SudoModeRecording.php';
require_once __DIR__ . '/Extensions/rust_oracle_listeners/Classes/DataHandlerHook.php';
require_once __DIR__ . '/Extensions/rust_oracle_listeners/Classes/Listeners.php';

/**
 * Records what event listeners of an extension do to access decisions: pages, menus, content and
 * the page cache of the frontend, logins, groups, forms, lists and trees of the backend, sudo mode
 * and files. For each event a listener refuses, grants or changes something, or fails. Also the
 * calls of the hooks of the DataHandler with their order and effects.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/AccessListenersOracleTest.php
 */
final class AccessListenersOracleTest extends BackendModulesOracleTest
{
    protected const FIXTURE = 'access-listeners.json';

    protected array $testExtensionsToLoad = ['crates/backend/oracle/Extensions/rust_oracle_listeners'];

    protected array $configurationToUseInTestInstance = [
        'SYS' => [
            'sitename' => 'Rust Modules',
            'systemMaintainers' => [1],
            // The testing framework has no page cache
            'caching' => ['cacheConfigurations' => ['pages' => ['backend' => Typo3DatabaseBackend::class]]],
        ],
        'FE' => ['cacheHash' => ['excludedParameters' => ['oracle_token', 'logintype']]],
    ];

    private const MTIME = 1767225600;

    private const FILES = [
        'fileadmin/oracle/plain.txt' => "plain\n",
        'fileadmin/oracle/signed.txt' => "signed\n",
        'fileadmin/oracle/refused.txt' => "refused\n",
        'fileadmin/oracle/locked.txt' => "locked\n",
        'fileadmin/secret/plain.txt' => "secret\n",
        'fileadmin/locked folder/plain.txt' => "plain\n",
        'private/plain.txt' => "plain\n",
        'private/refused.txt' => "refused\n",
        'private/broken.txt' => "broken\n",
    ];

    private const TYPOSCRIPT = <<<'TYPOSCRIPT'
        config.disableAllHeaderCode = 1
        page = PAGE
        page.10 = TEXT
        page.10.data = page:uid // page:title
        page.10.noTrimWrap = |page | |
        page.20 = HMENU
        page.20.1 = TMENU
        page.20.1.NO.stdWrap.field = title
        page.20.1.NO.doNotLinkIt = 1
        page.20.1.NO.wrapItemAndSub = |,
        page.30 = CONTENT
        page.30.table = tt_content
        page.30.select.orderBy = sorting
        page.30.renderObj = TEXT
        page.30.renderObj.field = header
        page.30.renderObj.noTrimWrap = | [|]|
        page.40 = TEXT
        page.40.value = no group
        page.40.noTrimWrap = | | |
        [usergroup("2")]
          page.40.value = group 2
        [global]
        page.50 = TEXT
        page.50.typolink.parameter.data = page:abstract
        page.50.typolink.returnLast = url
        TYPOSCRIPT;

    protected function setUp(): void
    {
        parent::setUp();
        foreach (self::FILES as $file => $content) {
            GeneralUtility::mkdir_deep(dirname($this->instancePath . '/' . $file));
            file_put_contents($this->instancePath . '/' . $file, $content);
            touch($this->instancePath . '/' . $file, self::MTIME);
        }
        $connection = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
        $connection->update('sys_template', ['config' => self::TYPOSCRIPT], ['pid' => 1]);
        $connection->update('pages', ['perms_everybody' => 0], ['uid' => 1]);
        $page = static fn(int $uid, string $title, array $more = []) => $connection->insert('pages', $more + [
            'uid' => $uid, 'pid' => 1, 'title' => $title, 'slug' => '/page-' . $uid, 'doktype' => 1, 'sorting' => 10000 + $uid,
            'perms_userid' => 1, 'perms_groupid' => 1, 'perms_user' => 31, 'perms_group' => 27, 'nav_hide' => 1,
        ]);
        // Sections whose access the listener decides, each with a page below
        foreach ([
            100 => ['Refused section', []],
            102 => ['Granted section', ['fe_group' => '9']],
            104 => ['Unhidden section', ['fe_group' => '9']],
            106 => ['Closed section', ['fe_group' => '9']],
            108 => ['Broken section', []],
        ] as $uid => [$title, $more]) {
            $page($uid, $title, $more + ['extendToSubpages' => 1]);
            $page($uid + 1, 'Below ' . $title, ['pid' => $uid]);
        }
        $page(110, 'Replaced');
        $page(111, 'Replacement');
        $page(112, 'For another group', ['fe_group' => '9']);
        $page(113, 'Not retrieved');
        $page(114, 'Another id');
        $page(115, 'Response');
        $page(116, 'Broken page');
        $page(117, 'Later response');
        $page(118, 'Not in the menu', ['nav_hide' => 0]);
        $page(119, 'For group 2', ['fe_group' => '2', 'nav_hide' => 0]);
        foreach (range(101, 105) as $file) {
            $page($file + 19, 'File ' . $file, ['abstract' => 't3://file?uid=' . $file]);
        }
        // The preview of hidden pages: the editor may read the first one only
        $page(130, 'Hidden', ['hidden' => 1]);
        $page(131, 'Refused section', ['hidden' => 1, 'perms_group' => 0]);
        $page(132, 'Hidden', ['hidden' => 1, 'perms_group' => 0]);
        $content = static fn(int $uid, string $header, array $more = []) => $connection->insert('tt_content', $more + [
            'uid' => $uid, 'pid' => 111, 'CType' => 'header', 'header' => $header, 'sorting' => $uid,
        ]);
        $content(200, 'Refused');
        $content(201, 'Granted');
        $content(202, 'Broken');
        $content(203, 'Filtered');
        $content(204, 'Regular');
        $content(205, 'For group 2', ['fe_group' => '2']);
        // On a page the editor may not edit
        $content(206, 'Granted', ['pid' => 9]);
        $content(207, 'Regular', ['pid' => 9]);

        $hash = GeneralUtility::makeInstance(PasswordHashFactory::class)->getDefaultHashInstance('BE')->getHashedPassword(self::PASSWORD);
        foreach (['ungrouped' => 3, 'grouped' => 4, 'broken groups' => 5, 'banned' => 6, 'sticky' => 7] as $name => $uid) {
            $connection->insert('be_users', ['uid' => $uid, 'pid' => 0, 'username' => $name, 'password' => $hash, 'usergroup' => '1', 'options' => 3, 'lang' => 'default']);
        }
        $connection->insert('fe_groups', ['uid' => 1, 'pid' => 6, 'title' => 'One']);
        $connection->insert('fe_groups', ['uid' => 2, 'pid' => 6, 'title' => 'Two']);
        foreach (['member' => '2', 'grouped' => '1', 'demoted' => '2', 'banned' => '2'] as $name => $groups) {
            $connection->insert('fe_users', ['pid' => 0, 'username' => $name, 'password' => $hash, 'usergroup' => $groups]);
        }
        $this->storages($connection);
    }

    private function storages(Connection $connection): void
    {
        $flexForm = static fn(string $path): string => '<?xml version="1.0" encoding="utf-8" standalone="yes" ?><T3FlexForms><data><sheet index="sDEF"><language index="lDEF"><field index="basePath"><value index="vDEF">' . $path . '</value></field><field index="pathType"><value index="vDEF">relative</value></field><field index="caseSensitive"><value index="vDEF">1</value></field></language></sheet></data></T3FlexForms>';
        foreach ([1 => ['fileadmin', 'fileadmin/', 1], 2 => ['private', 'private/', 0]] as $uid => [$name, $path, $public]) {
            $connection->insert('sys_file_storage', [
                'uid' => $uid, 'pid' => 0, 'name' => $name, 'driver' => 'Local', 'configuration' => $flexForm($path), 'is_default' => $public,
                'is_browsable' => 1, 'is_public' => $public, 'is_writable' => 1, 'is_online' => 1, 'auto_extract_metadata' => 0, 'processingfolder' => '',
            ]);
        }
        foreach ([
            101 => [1, '/oracle/plain.txt'],
            102 => [1, '/oracle/signed.txt'],
            103 => [2, '/plain.txt'],
            104 => [2, '/refused.txt'],
            105 => [2, '/broken.txt'],
        ] as $uid => [$storage, $identifier]) {
            $connection->insert('sys_file', [
                'uid' => $uid, 'pid' => 0, 'storage' => $storage, 'type' => 1, 'identifier' => $identifier, 'name' => basename($identifier),
                'extension' => 'txt', 'mime_type' => 'text/plain', 'size' => 6, 'missing' => 0, 'identifier_hash' => sha1($identifier),
                'folder_hash' => sha1(dirname($identifier) === '/' ? '/' : dirname($identifier) . '/'),
            ]);
        }
    }

    protected function uploadedFiles(array $files): array
    {
        return array_map(static function (array $file): UploadedFile {
            $path = Environment::getPublicPath() . '/typo3temp/' . sha1($file['name']);
            copy(rtrim(ORIGINAL_ROOT, '/') . '/' . $file['source'], $path);
            touch($path, 1733400000);
            return new UploadedFile($path, filesize($path), UPLOAD_ERR_OK, $file['name'], 'application/octet-stream');
        }, $files);
    }

    protected function environment(): array
    {
        $environment = parent::environment();
        $environment['files'] += self::FILES;
        $environment['mtime'] = self::MTIME;
        $environment['uniqueIds'] = true;
        foreach (['processDatamapClass', 'processCmdmapClass', 'checkModifyAccessList'] as $list) {
            $environment['dataHandlerHooks'][$list] = array_values($GLOBALS['TYPO3_CONF_VARS']['SC_OPTIONS']['t3lib/class.t3lib_tcemain.php'][$list]);
        }
        return $environment;
    }

    protected function observedTables(): array
    {
        $connection = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
        return SudoModeRecording::sessions(parent::observedTables()) + [
            'sys_file' => $connection->executeQuery('SELECT uid, storage, identifier, missing FROM sys_file ORDER BY uid')->fetchAllAssociative(),
            'tt_content' => $connection->executeQuery('SELECT uid, pid, header, subheader, categories, deleted FROM tt_content ORDER BY uid')->fetchAllAssociative(),
            'sys_category' => $connection->executeQuery('SELECT uid, pid, title, deleted FROM sys_category ORDER BY uid')->fetchAllAssociative(),
            'fe_sessions' => $connection->executeQuery('SELECT ses_userid FROM fe_sessions')->fetchAllAssociative(),
        ];
    }

    public static function scenarios(): \Generator
    {
        $https = 'https://localhost';
        $login = static fn(string $username, string $query = '', string $password = self::PASSWORD): array => ['POST', $https . '/typo3/login?loginProvider=1433416747' . $query, ['body' => [
            'login_status' => 'login',
            'username' => $username,
            'p_field' => '',
            'userident' => $password,
            'loginRefresh' => '',
            '__RequestToken' => '{requestToken}',
            'commandLI' => '',
        ]]];
        $loginPage = ['GET', $https . '/typo3/login', ['compare' => false]];
        $main = ['GET', $https . '/typo3/main?token={token:/typo3/main}', ['headers' => ['Referer' => $https . '/typo3/login'], 'compare' => false]];
        $start = static fn(string $username): array => [$loginPage, $login($username), $main];
        $backend = static fn(string $path, string $query = '', array $body = []): array => [
            $body === [] ? 'GET' : 'POST',
            $https . $path . '?token={token:' . $path . '}' . ($query !== '' ? '&' . $query : ''),
            ['headers' => ['Referer' => $https . '/typo3/main']] + ($body !== [] ? ['body' => $body] : []),
        ];
        $page = static fn(string $path, array $headers = [], array $more = []): array => ['GET', $https . $path, ['headers' => $headers] + $more];

        yield 'pages' => [[
            $page('/'),
            ...array_map(static fn(int $uid): array => $page('/page-' . $uid), range(101, 119)),
        ]];
        yield 'menu and content' => [[
            $page('/page-111'),
            // the cached page
            $page('/page-111', [], ['sql' => ["UPDATE tt_content SET header = 'Changed' WHERE uid = 204"]]),
            $page('/page-111', ['X-Variant' => 'other']),
            $page('/page-111', [], ['sql' => ["UPDATE tt_content SET header = 'Changed again' WHERE uid = 204"]]),
            $page('/page-111', ['X-Fresh' => '1']),
            $page('/page-111'),
        ]];
        $member = static fn(string $name, string $query = '?oracle_token=fe', string $password = self::PASSWORD): array => ['POST', $https . '/page-119' . $query, ['body' => ['logintype' => 'login', 'user' => $name, 'pass' => $password]]];
        yield 'website users' => [[
            $page('/page-119'),
            $member('member', ''),
            $member('member', '?oracle_token=be'),
            $member('member', '?oracle_token=fe', 'wrong'),
            $member('nobody'),
            $member('member'),
            $page('/page-119'),
            ['GET', $https . '/page-111?logintype=logout', []],
            $page('/page-119'),
        ]];
        foreach (['grouped', 'demoted', 'banned'] as $name) {
            yield 'website user ' . $name => [[$member($name), $page('/page-119'), $page('/page-111')]];
        }
        $dump = ['GET', $https . '{url:/index.php}', []];
        yield 'files' => [[
            $page('/page-120'),
            $page('/page-121'),
            ...array_merge(...array_map(static fn(int $uid): array => [$page('/page-' . $uid), $dump], [122, 123, 124])),
            ['GET', $https . '{url:/index.php}1', []],
        ]];
        yield 'logins' => [[
            $loginPage,
            $login('editor', '', 'wrong'),
            $loginPage,
            $login('nobody'),
            $loginPage,
            $login('editor', '&oracle_no_token=1'),
            ['POST', $https . '/typo3/login?loginProvider=1433416747&oracle_token=be', ['body' => ['login_status' => 'login', 'username' => 'editor', 'userident' => self::PASSWORD, '__RequestToken' => 'wrong']]],
            $main,
        ]];
        foreach (['ungrouped', 'grouped', 'broken groups', 'banned'] as $name) {
            yield 'backend user ' . $name => [[
                $loginPage,
                $login($name),
                $main,
                $backend('/typo3/module/content/records', 'id=111'),
            ]];
        }
        yield 'preview' => [[
            ...$start('editor'),
            $page('/page-130'),
            $page('/page-131'),
            $page('/page-132'),
        ]];
        yield 'logout' => [[
            ...$start('sticky'),
            $backend('/typo3/logout'),
            $backend('/typo3/module/content/records', 'id=1'),
        ]];
        yield 'switch user' => [[
            ...$start('admin'),
            $backend('/typo3/ajax/switch/user', '', ['targetUser' => '6']),
        ]];
        yield 'switch to editor' => [[
            ...$start('admin'),
            $backend('/typo3/ajax/switch/user', '', ['targetUser' => '2']),
        ]];
        $edit = static fn(int $uid): array => $backend('/typo3/record/edit', http_build_query(['edit' => ['tt_content' => [$uid => 'edit']], 'returnUrl' => '/typo3/main']));
        foreach (['admin', 'editor'] as $user) {
            yield $user . ' records' => [[
                ...$start($user),
                $backend('/typo3/ajax/module-menu'),
                $backend('/typo3/module/content/records', 'id=111'),
                $backend('/typo3/module/content/records', 'id=9'),
                $backend('/typo3/module/content/records', 'id=6'),
                $backend('/typo3/module/web/layout', 'id=111'),
                $backend('/typo3/module/web/layout', 'id=113'),
                $edit(200),
                $edit(201),
                $edit(202),
                $edit(204),
                $edit(206),
                $edit(207),
                $backend('/typo3/ajax/page/tree/fetchData'),
                $backend('/typo3/ajax/page/tree/filterData', 'q=special'),
                $backend('/typo3/ajax/page/tree/filterData', 'q=Home'),
                $backend('/typo3/ajax/page/tree/filterData', 'q=section'),
                $backend('/typo3/module/listeners'),
                ['GET', $https . '/typo3/module/changed?token={token:/typo3/module/changed}', ['ported' => $user !== 'admin']],
            ]];
        }
        $verify = static fn(string $password): array => ['POST', $https . '{url:/typo3/ajax/sudo-mode/verify}', [
            'headers' => ['Referer' => $https . '/typo3/main'],
            'body' => ['password' => $password],
        ]];
        $email = static fn(string $email, array $more = []): array => $backend('/typo3/ajax/record/process', '', $more + ['data' => ['be_users' => [2 => ['email' => $email]]]]);
        yield 'sudo mode' => [[
            ...$start('admin'),
            $email('trusted@example.com', ['oracle' => 'trusted']),
            $email('asked@example.com', ['oracle' => 'other']),
            $verify('wrong'),
            $verify('second factor'),
            $email('granted@example.com'),
        ]];
        $records = static fn(array $body): array => $backend('/typo3/ajax/record/process', '', $body);
        foreach (['admin', 'editor'] as $user) {
            yield $user . ' data map' => [[
                ...$start($user),
                $records(['data' => ['tt_content' => ['204' => ['header' => 'changed']]]]),
                $records(['data' => ['tt_content' => ['204' => ['header' => 'skipped'], '207' => ['header' => 'completed']]]]),
                $records(['data' => ['tt_content' => ['200' => ['header' => 'refused'], '206' => ['header' => 'granted']]]]),
                $records(['data' => ['tt_content' => ['NEW1' => ['pid' => '111', 'CType' => 'header', 'header' => 'completed']]]]),
                $records(['data' => [
                    'tt_content' => ['NEW1' => ['pid' => '111', 'CType' => 'header', 'header' => 'with category', 'categories' => 'NEW2']],
                    'sys_category' => ['NEW2' => ['pid' => '6', 'title' => 'New category']],
                ]]),
                // The hook waits for the relation
                $records(['data' => [
                    'tt_content' => ['NEW1' => ['pid' => '111', 'CType' => 'textmedia', 'header' => 'with file', 'assets' => 'NEW3']],
                    'sys_file_reference' => ['NEW3' => ['pid' => '111', 'uid_local' => '101']],
                ]]),
                $records(['data' => ['sys_category' => ['1' => ['title' => 'Refused table']]]]),
                $records(['data' => ['backend_layout' => ['1' => ['title' => 'Granted table']]]]),
                $records(['data' => ['tt_content' => ['204' => ['header' => 'written'], '205' => ['header' => 'broken']]]]),
            ]];
            yield $user . ' command map' => [[
                ...$start($user),
                $records(['cmd' => ['tt_content' => ['204' => ['copy' => '111']]]]),
                $records(['cmd' => ['tt_content' => ['204' => ['copy' => ['action' => 'paste', 'target' => '111', 'update' => ['colPos' => '0', 'header' => 'Pasted']]]]]]),
                $records(['cmd' => ['tt_content' => ['204' => ['move' => '2']]]]),
                $records(['cmd' => ['tt_content' => ['201' => ['delete' => '1'], '202' => ['delete' => '1'], '203' => ['delete' => '1'], '204' => ['delete' => '1']]]]),
                $records(['cmd' => ['tt_content' => ['200' => ['archive' => '1'], '205' => ['delete' => '1']]]]),
            ]];
        }
        $process = static fn(string $kind, array $command): array => $backend('/typo3/ajax/file/process', '', ['data' => [$kind => [$command]]]);
        $with = static fn(array $step, array $options): array => [$step[0], $step[1], $options + $step[2]];
        yield 'file commands' => [[
            ...$start('admin'),
            $backend('/typo3/ajax/filestorage/tree/fetchData'),
            $process('delete', ['data' => '1:/oracle/locked.txt']),
            $process('copy', ['data' => '1:/oracle/locked.txt', 'target' => '1:/secret/']),
            // The answers have the time a file was created
            $with($process('copy', ['data' => '1:/oracle/plain.txt', 'target' => '1:/secret/', 'altName' => '1']), ['compare' => false]),
            $process('move', ['data' => '1:/oracle/locked.txt', 'target' => '1:/secret/']),
            $process('rename', ['data' => '1:/oracle/plain.txt', 'target' => 'locked.txt']),
            $process('rename', ['data' => '1:/oracle/refused.txt', 'target' => 'locked too.txt']),
            $process('newfile', ['data' => 'locked new.txt', 'target' => '1:/oracle/']),
            $with($process('newfile', ['data' => 'new.txt', 'target' => '1:/oracle/']), ['compare' => false]),
            $process('newfolder', ['data' => 'locked new', 'target' => '1:/oracle/']),
            $process('editfile', ['data' => 'locked by content', 'target' => '1:/oracle/plain.txt']),
            $process('rename', ['data' => '1:/oracle/', 'target' => 'locked']),
            $process('copy', ['data' => '1:/locked folder/', 'target' => '1:/oracle/']),
            $process('move', ['data' => '1:/locked folder/', 'target' => '1:/oracle/']),
            $process('delete', ['data' => '1:/locked folder/']),
            ['POST', $https . '/typo3/ajax/file/process?token={token:/typo3/ajax/file/process}', [
                'body' => ['data' => ['upload' => [ ['data' => '1', 'target' => '1:/oracle/']]]],
                'uploadedFiles' => ['upload_1' => ['source' => 'typo3/sysext/extbase/Tests/Functional/Mvc/Controller/Fixture/Uploads/test.txt', 'name' => 'renamed.txt']],
                'compare' => false,
            ]],
            ['POST', $https . '/typo3/ajax/file/process?token={token:/typo3/ajax/file/process}', [
                'body' => ['data' => ['upload' => [ ['data' => '1', 'target' => '1:/oracle/']]]],
                'uploadedFiles' => ['upload_1' => ['source' => 'typo3/sysext/extbase/Tests/Functional/Mvc/Controller/Fixture/Uploads/test.txt', 'name' => 'locked upload.txt']],
            ]],
            $backend('/typo3/wizard/record/browse', http_build_query(['mode' => 'file', 'expandFolder' => '1:/oracle/'])),
            $edit(204),
            $backend('/typo3/wizard/link/browse', http_build_query(['P' => ['table' => 'tt_content', 'field' => 'header_link', 'uid' => 204]])),
        ]];
    }
}
