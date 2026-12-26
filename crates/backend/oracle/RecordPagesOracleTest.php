<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

use PHPUnit\Framework\Attributes\DataProvider;
use PHPUnit\Framework\Attributes\Test;
use TYPO3\CMS\Backend\CodeEditor\CodeEditor;
use TYPO3\CMS\Backend\Module\ModuleInterface;
use TYPO3\CMS\Backend\Routing\Router;
use TYPO3\CMS\Core\Cache\CacheManager;
use TYPO3\CMS\Core\Controller\ErrorPageController;
use TYPO3\CMS\Core\Core\Bootstrap;
use TYPO3\CMS\Core\Core\ClassLoadingInformation;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Core\RequestId;
use TYPO3\CMS\Core\Crypto\PasswordHashing\PasswordHashFactory;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Database\ReferenceIndex;
use TYPO3\CMS\Core\Error\Http\StatusException;
use TYPO3\CMS\Core\Http\Application;
use TYPO3\CMS\Core\Http\MiddlewareStackResolver;
use TYPO3\CMS\Core\Http\ServerRequest;
use TYPO3\CMS\Core\Imaging\IconRegistry;
use TYPO3\CMS\Core\Package\Cache\PackageDependentCacheIdentifier;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\Core\Page\ImportMapFactory;
use TYPO3\CMS\Core\Resource\StorageRepository;
use TYPO3\CMS\Core\Tests\Functional\SiteHandling\SiteBasedTestTrait;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\TestingFramework\Core\Functional\Framework\FrameworkState;
use TYPO3\TestingFramework\Core\Functional\Framework\Frontend\InternalRequestContext;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

require_once __DIR__ . '/../../schema/oracle/StoredSchema.php';
require_once __DIR__ . '/../../schema/oracle/DataSetsOfTheSystem.php';

/**
 * Records the backend pages around single records, for an administrator and an editor with
 * restricted permissions, through TYPO3's `Core\Http\Application`, with the database after every
 * request (the tables that changed since the request before). Each group of scenarios has its own
 * fixture:
 *
 * - `new-pages.json`: the page wizard (`wizard_page_*`, `wizard_config`, `wizard_submit`),
 *   "Create multiple pages" (`pages_new`) and the page position map (`db_new_pages`)
 * - `element-information.json`: `show_item` of records, files and folders
 * - `record-history.json`: `record_history` with settings, differences and rollback
 * - `root-pages.json`: pages on the root level, which get a site configuration, with the files
 *   below `typo3conf/sites` after every request
 *
 * Placeholders of the request templates are resolved from the responses before:
 * `{requestToken}`, `{token:<path>}`, `{location}` and `{new:<table>}`.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/RecordPagesOracleTest.php
 */
final class RecordPagesOracleTest extends FunctionalTestCase
{
    use \TYPO3\CMS\RustOracle\Schema\DataSetsOfTheSystem;

    use SiteBasedTestTrait;

    protected const LANGUAGE_PRESETS = [
        'EN' => ['id' => 0, 'title' => 'English', 'locale' => 'en_US.UTF-8'],
        'DE' => ['id' => 1, 'title' => 'Deutsch', 'locale' => 'de_DE.UTF-8'],
        'FR' => ['id' => 2, 'title' => 'Français', 'locale' => 'fr_FR.UTF-8'],
    ];

    protected array $coreExtensionsToLoad = ['fluid_styled_content', 'felogin', 'filelist', 'info', 'setup', 'belog', 'beuser', 'tstemplate', 'viewpage'];

    protected array $configurationToUseInTestInstance = [
        'SYS' => [
            'sitename' => 'Rust Records',
        ],
        'GFX' => [
            'processor_enabled' => false,
        ],
    ];

    private const PASSWORD = 'password';

    /**
     * The modification time of the files and folders the scenarios start with.
     */
    private const MTIME = 1767225600;

    private const IMAGES = 'typo3/sysext/core/Tests/Functional/Imaging/Fixtures/';

    /**
     * The files of `fileadmin/` the scenarios start with, in the order they are indexed (their
     * `sys_file` uid): content or `@<path below the repository>`.
     */
    private const FILES = [
        'fileadmin/user_upload/image.jpg' => '@' . self::IMAGES . 'file.jpg',
        'fileadmin/user_upload/logo.png' => '@' . self::IMAGES . 'file.png',
        'fileadmin/user_upload/photo.gif' => '@' . self::IMAGES . 'file.gif',
        'fileadmin/user_upload/notes.txt' => "Notes of the editor\n",
        'fileadmin/user_upload/drawing.svg' => '@' . self::IMAGES . 'file.svg',
        'fileadmin/user_upload/sound.mp3' => "ID3\x03\x00\x00\x00\x00\x00\x00",
        'fileadmin/user_upload/missing.txt' => "Removed later\n",
        'fileadmin/documents/manual.txt' => "Manual\n",
        'fileadmin/private/secret.txt' => "Secret\n",
    ];

    /**
     * Empty folders of `fileadmin/` the scenarios start with.
     */
    private const FOLDERS = [
        'fileadmin/user_upload/empty',
    ];

    /**
     * The file references the scenarios start with.
     */
    private const REFERENCES = [
        ['uid' => 1, 'pid' => 1, 'uid_local' => 1, 'uid_foreign' => 110, 'tablenames' => 'tt_content', 'fieldname' => 'assets', 'sorting_foreign' => 1, 'alternative' => 'Alternative of the reference'],
        ['uid' => 2, 'pid' => 1, 'uid_local' => 4, 'uid_foreign' => 110, 'tablenames' => 'tt_content', 'fieldname' => 'assets', 'sorting_foreign' => 2, 'hidden' => 1],
        ['uid' => 3, 'pid' => 9, 'uid_local' => 1, 'uid_foreign' => 90, 'tablenames' => 'tt_content', 'fieldname' => 'assets', 'sorting_foreign' => 1],
        ['uid' => 4, 'pid' => 1, 'uid_local' => 1, 'uid_foreign' => 999, 'tablenames' => 'tt_content', 'fieldname' => 'assets', 'sorting_foreign' => 1],
    ];

    private const FLEX_FORM = '<?xml version="1.0" encoding="utf-8" standalone="yes" ?>' . "\n" . '<T3FlexForms><data>%s</data></T3FlexForms>';

    /**
     * The tables written after every request, with the columns and order they are compared in.
     */
    private const OBSERVED_TABLES = [
        'be_sessions' => ['*', 'ses_id'],
        'be_users' => ['uid, username, lastlogin, uc, user_settings', 'uid'],
        'sys_log' => ['*', 'uid'],
        'sys_history' => ['*', 'uid'],
        'sys_refindex' => ['*', 'hash'],
        'pages' => ['*', 'uid'],
        'tt_content' => ['*', 'uid'],
        'sys_category' => ['*', 'uid'],
        'sys_category_record_mm' => ['*', 'uid_foreign, uid_local, tablenames, fieldname'],
        'sys_file' => ['*', 'uid'],
        'sys_file_metadata' => ['*', 'uid'],
        'sys_file_reference' => ['*', 'uid'],
    ];

    /**
     * The fixtures by the first word of the scenario names.
     */
    private const FIXTURES = [
        'pages' => 'new-pages.json',
        'information' => 'element-information.json',
        'history' => 'record-history.json',
        'sites' => 'root-pages.json',
    ];

    private static array $environment = [];
    private static string $languageDomainCacheBust = '';
    private static array $scenarios = [];
    private int $scenarioStart = 0;

    public static function scenarios(): \Generator
    {
        $https = 'https://localhost';
        // slashes stay as they are: `Uri::getQuery()`, the oracle's REQUEST_URI, decodes them
        $query = static fn(array $parameters): string => str_replace('%2F', '/', http_build_query($parameters, '', '&', PHP_QUERY_RFC3986));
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
        $page = static fn(string $path, array|string $parameters = [], ?array $body = null): array => [
            $body === null ? 'GET' : 'POST',
            $https . '/typo3' . $path . '?token={token:/typo3' . $path . '}' . ($parameters !== [] ? '&' . (is_array($parameters) ? $query($parameters) : $parameters) : ''),
            ['headers' => ['Referer' => $https . '/typo3/main']] + ($body === null ? [] : ['body' => $body]),
        ];
        $records = static fn(int $id): array => ['GET', $https . '/typo3/module/content/records?token={token:/typo3/module/content/records}&id=' . $id, ['headers' => ['Referer' => $https . '/typo3/main'], 'compare' => false]];
        $returnUrl = static fn(int $id): string => '&returnUrl=/typo3/module/content/records%3Ftoken%3D{token:/typo3/module/content/records}%26id%3D' . $id;
        $process = static fn(array $parameters): array => $page('/ajax/record/process', [], $parameters);

        // the page wizard, as `page-wizard.ts` sends its requests
        $position = static fn(int $pageUid, string $insertPosition = 'inside'): array => ['pageUid' => (string)$pageUid, 'insertPosition' => $insertPosition];
        $doktypes = static fn(array $data): array => $page('/ajax/wizard/page/doktypes', ['data' => $data]);
        $detail = static fn(array $parameters): array => $page('/ajax/wizard/page/page-detail', $parameters);
        $processed = static fn(int $pageUid, array $fields): array => $page('/ajax/wizard/page/processed-value', ['fields' => $fields, 'pageUid' => $pageUid]);
        $steps = static fn(array $data, string $mode = 'page_wizard'): array => $page('/ajax/wizard/config', ['mode' => $mode, 'data' => $data]);
        $submit = static fn(array $fields, array $data): array => $page('/ajax/wizard/submit', ['mode' => 'page_wizard'], $data + ($fields === [] ? [] : ['data' => ['pages' => ['{new:pages}' => $fields]]]));
        $newPages = static fn(int $id, ?array $body = null): array => $page('/pages/new', ['id' => $id], $body);
        $lines = static fn(array $lines, array $options = []): array => ['pages' => array_combine(
            array_map(static fn(int $index): string => 'NEW' . $index, array_keys($lines)),
            array_map(static fn(array $line): array => ['title' => $line[0], 'doktype' => $line[1]], $lines)
        )] + array_fill_keys($options, '1') + ['create' => 'Create pages'];
        // the links to "Create multiple pages" and the position map
        $links = [
            $page('/ajax/context-menu', ['table' => 'pages', 'uid' => 6]),
            $page('/record/new', ['id' => 6, 'pagesOnly' => 1]),
        ];
        $follow = ['GET', $https . '{location}', ['headers' => ['Referer' => $https . '/typo3/main']]];

        yield 'pages admin' => [array_merge($start('admin'), [
            $doktypes(['position' => $position(1)]),
            $doktypes(['position' => $position(2, 'after')]),
            $doktypes(['position' => $position(1, 'after')]),
            $doktypes(['position' => $position(999)]),
            $detail(['pageUid' => 0]),
            $detail(['pageUid' => 4]),
            $detail(['pageUid' => 13]),
            $detail(['pageUid' => 999]),
            $detail([]),
            $steps(['position' => $position(1), 'doktype' => '1']),
            $processed(1, ['title' => 'New & shiny', 'slug' => '/new-shiny', 'nav_title' => '', 'hidden' => '1', 'nav_hide' => '0']),
            $submit(['title' => 'New & shiny', 'slug' => '/new-shiny', 'nav_title' => '', 'hidden' => '1', 'nav_hide' => '0'], ['position' => $position(1), 'doktype' => '1']),
            $steps(['position' => $position(4, 'after'), 'doktype' => '4']),
            $processed(1, ['title' => 'To Home', 'shortcut_mode' => '0', 'shortcut' => 'pages_1']),
            $submit(['title' => 'To Home', 'slug' => '', 'hidden' => '0', 'nav_hide' => '1', 'shortcut_mode' => '0', 'shortcut' => 'pages_1'], ['position' => $position(4, 'after'), 'doktype' => '4']),
            $steps(['position' => $position(6), 'doktype' => '3']),
            $submit(['title' => 'External', 'url' => 'https://example.com/', 'link' => 'https://example.com/'], ['position' => $position(6), 'doktype' => '3']),
            $steps(['position' => $position(6), 'doktype' => '7']),
            $steps(['position' => $position(6), 'doktype' => '254']),
            $submit(['title' => 'Folder'], ['position' => $position(6), 'doktype' => '254']),
            $steps(['position' => $position(6), 'doktype' => '199']),
            $submit(['title' => '---'], ['position' => $position(7, 'after'), 'doktype' => '199']),
            $steps(['position' => $position(0), 'doktype' => '6']),
            $submit(['title' => 'Root folder'], ['position' => $position(1, 'after'), 'doktype' => '254']),
            $steps(['position' => $position(1)]),
            $steps(['position' => $position(1), 'doktype' => '42']),
            $steps(['doktype' => '1'], 'unknown_wizard'),
            $submit([], ['position' => $position(1), 'doktype' => '1']),
            $submit(['title' => 'No position'], ['doktype' => '1']),
            $submit(['title' => 'No type'], ['position' => $position(1)]),
            $submit(['title' => 'Nowhere'], ['position' => $position(999), 'doktype' => '1']),
            ...$links,
            $newPages(1),
            $newPages(1, $lines([['First', '1'], ['', '1'], ['Second & more', '254'], ['Third', '4']])),
            $follow,
            $newPages(2, $lines([['Last one', '1'], ['Really last', '1']], ['createInListEnd', 'hidePages', 'hidePagesInMenus'])),
            $follow,
            $newPages(2, $lines([['', '1'], [' ', '1']])),
            $follow,
            $newPages(14, $lines([['Only child', '1']], ['createInListEnd'])),
            $follow,
            $newPages(999),
            $newPages(0),
            $records(1),
            $page('/record/new-page', 'id=1' . $returnUrl(1)),
            $page('/record/new-page', ['id' => 2]),
            $page('/record/new-page', ['id' => 14]),
            $page('/record/new-page', ['id' => 9]),
            $page('/record/new-page', ['id' => 0]),
            $page('/record/new-page', ['id' => 999]),
        ])];
        yield 'pages editor' => [array_merge($start('editor'), [
            $doktypes(['position' => $position(1)]),
            $doktypes(['position' => $position(9)]),
            $doktypes(['position' => $position(9, 'after')]),
            $doktypes(['position' => $position(1, 'after')]),
            $detail(['pageUid' => 0]),
            $detail(['pageUid' => 9]),
            $steps(['position' => $position(1), 'doktype' => '1']),
            $processed(1, ['title' => 'By the editor', 'hidden' => '1']),
            $processed(999, ['title' => 'By the editor']),
            $submit(['title' => 'By the editor', 'slug' => '/by-the-editor', 'hidden' => '1', 'nav_hide' => '1'], ['position' => $position(1), 'doktype' => '1']),
            $steps(['position' => $position(6), 'doktype' => '4']),
            $submit(['title' => 'Shortcut'], ['position' => $position(6), 'doktype' => '4']),
            $steps(['position' => $position(6), 'doktype' => '3']),
            $submit(['title' => 'Not my type', 'url' => 'https://example.com/'], ['position' => $position(6), 'doktype' => '3']),
            $steps(['position' => $position(9), 'doktype' => '1']),
            $submit(['title' => 'Below read only'], ['position' => $position(9), 'doktype' => '1']),
            ...$links,
            $newPages(1),
            $newPages(1, $lines([['Editor first', '1'], ['Editor second', '254']], ['createInListEnd'])),
            $follow,
            $newPages(9),
            $newPages(9, $lines([['Not allowed', '1']])),
            $newPages(0),
            $records(1),
            $page('/record/new-page', 'id=1' . $returnUrl(1)),
            $page('/record/new-page', ['id' => 9]),
            $page('/record/new-page', ['id' => 0]),
        ])];
        yield 'pages TSconfig' => [array_merge($start('admin'), [
            $doktypes(['position' => $position(1)]),
            $steps(['position' => $position(1), 'doktype' => '1']),
            ...$links,
            $newPages(1),
            $page('/record/new-page', ['id' => 1]),
            $page('/record/new', ['id' => 1]),
        ]), ['admin' => implode("\n", [
            'options.hideRecords.pages = 5,7',
            'page.TCEFORM.pages.doktype.removeItems = 3,7',
            'page.TCEFORM.pages.doktype.altLabels.1 = Page of the site',
            'page.TCEFORM.pages.nav_title.disabled = 1',
            'page.TCAdefaults.pages.title = Untitled',
            'page.mod.newPageWizard.override = pages_new',
        ])]];
        yield 'pages denied' => [array_merge($start('admin'), [
            ...$links,
            $newPages(1),
            $page('/record/new-page', ['id' => 1]),
        ]), ['admin' => implode("\n", [
            'page.TCEFORM.pages.doktype.keepItems = 3',
            'page.mod.web_list.deniedNewTables = pages',
        ])]];

        // access.csv: pages the editor may not see, outside of the mounts, deleted or read-only
        yield 'pages access editor' => [array_merge($start('editor'), [
            ...$links,
            $doktypes(['position' => $position(37)]),
            // a translation with PAGE_NEW but without PAGE_SHOW, in the web mount by its parent
            $doktypes(['position' => $position(41)]),
            $doktypes(['position' => $position(30)]),
            $doktypes(['position' => $position(31)]),
            $detail(['pageUid' => 30]),
            $detail(['pageUid' => 31]),
            $processed(30, ['title' => 'Invisible']),
            $processed(31, ['title' => 'Outside']),
            $newPages(30),
            $newPages(31),
            $newPages(37, $lines([['Below create', '1']])),
            $newPages(1, $lines([['Between', '1']])),
            $follow,
            $page('/record/new-page', ['id' => 1]),
            $page('/record/new-page', ['id' => 9]),
            $page('/record/new-page', ['id' => 38]),
            $page('/record/new-page', ['id' => 39]),
            $page('/record/new-page', ['id' => 30]),
            $page('/record/new-page', ['id' => 31]),
        ])];
        yield 'pages access reader' => [array_merge($start('reader'), [
            ['GET', $https . '/typo3/ajax/context-menu?token={token:/typo3/ajax/context-menu}&table=pages&uid=6', []],
            $links[1],
            $page('/record/new-page', ['id' => 1]),
            $doktypes(['position' => $position(1)]),
            $steps(['position' => $position(1), 'doktype' => '1']),
            $page('/ajax/wizard/submit', ['mode' => 'page_wizard'], ['position' => $position(1), 'doktype' => '1', 'data' => ['pages' => ['NEW1a2b' => ['title' => 'By the reader']]]]),
        ])];
        yield 'pages access admin' => [array_merge($start('admin'), [
            ...$links,
            $page('/record/new-page', ['id' => 30]),
            $newPages(30),
            $doktypes(['position' => $position(31)]),
        ])];

        $toRoot = $position(1, 'after');
        $layout = static fn(int $id): array => ['GET', $https . '/typo3/module/web/layout?token={token:/typo3/module/web/layout}&id=' . $id, ['headers' => ['Referer' => $https . '/typo3/main']]];
        $list = static fn(int $id): array => ['GET', $https . '/typo3/module/content/records?token={token:/typo3/module/content/records}&id=' . $id, ['headers' => ['Referer' => $https . '/typo3/main']]];
        yield 'sites admin' => [array_merge($start('admin'), [
            ...$links,
            $steps(['position' => $toRoot, 'doktype' => '1']),
            // 20 to 22
            $submit(['title' => 'Second root', 'slug' => '/second', 'hidden' => '0'], ['position' => $toRoot, 'doktype' => '1']),
            $layout(20),
            $page('/record/info', ['table' => 'pages', 'uid' => 20]),
            $page('/record/history', ['element' => 'pages:20']),
            ['GET', $https . '/autogenerated-20/', []],
            $submit(['title' => 'Root shortcut', 'shortcut' => 'pages_1', 'hidden' => '0'], ['position' => $toRoot, 'doktype' => '4']),
            $submit(['title' => 'Root link', 'url' => 'https://example.com/', 'link' => 'https://example.com/'], ['position' => $toRoot, 'doktype' => '3']),
            // 23 to 25, the folder without a site
            $newPages(0, $lines([['Root line', '1'], ['Root folder', '254'], ['Root line two', '4']])),
            $follow,
            // below the new root pages
            $submit(['title' => 'Below the second root'], ['position' => $position(20), 'doktype' => '1']),
            $submit(['title' => 'Below the second root'], ['position' => $position(20), 'doktype' => '1']),
            $layout(26),
            $records(1),
            $process(['data' => ['pages' => ['NEW5f2a1b' => ['pid' => '0', 'title' => 'By the page tree', 'doktype' => '1']]]]),
            $process(['data' => ['pages' => ['NEW7c3d4e' => ['pid' => '1', 'title' => 'Site root below', 'doktype' => '1', 'is_siteroot' => '1']]]]),
            $process(['cmd' => ['pages' => [4 => ['copy' => '0']]]]),
            $page('/record/commit', ['data' => ['pages' => ['NEW9e8d7c' => ['pid' => '-1', 'title' => 'By tce_db', 'doktype' => '1']]]]),
            $layout(28),
            $layout(1),
            // a translated root page has the site of its parent
            $process(['cmd' => ['pages' => [1 => ['localize' => '2']]]]),
        ])];
        yield 'sites editor' => [array_merge($start('editor'), [
            $steps(['position' => $position(1), 'doktype' => '1']),
            $submit(['title' => 'Not allowed'], ['position' => $toRoot, 'doktype' => '1']),
        ])];
        // a site of the page uid 20 exists already
        yield 'sites existing' => [array_merge($start('admin'), [
            $steps(['position' => $toRoot, 'doktype' => '1']),
            $submit(['title' => 'With a site'], ['position' => $toRoot, 'doktype' => '1']),
            $layout(20),
        ])];
        // a file in the place of the folder: the user gets a warning
        yield 'sites blocked' => [array_merge($start('admin'), [
            $steps(['position' => $toRoot, 'doktype' => '1']),
            $submit(['title' => 'Without a site'], ['position' => $toRoot, 'doktype' => '1']),
            $list(20),
            $process(['data' => ['pages' => ['NEW5f2a1b' => ['pid' => '0', 'title' => 'With a site', 'doktype' => '1']]]]),
        ])];
        // the folder cannot be created
        yield 'sites readonly' => [array_merge($start('admin'), [
            $steps(['position' => $toRoot, 'doktype' => '1']),
            $submit(['title' => 'Without a site'], ['position' => $toRoot, 'doktype' => '1']),
            $list(1),
        ])];
        // outside of the command line the base has the host
        yield 'sites web' => [array_merge($start('admin'), [
            $steps(['position' => $toRoot, 'doktype' => '1']),
            $submit(['title' => 'With the host'], ['position' => $toRoot, 'doktype' => '1']),
            $layout(20),
        ])];

        $show = static fn(string $table, int|string $uid): array => $page('/record/info', ['table' => $table, 'uid' => $uid]);
        yield 'information admin' => [array_merge($start('admin'), [
            $show('pages', 1),
            $show('pages', 2),
            $show('pages', 4),
            $show('pages', 15),
            $show('pages', 7),
            $show('pages', 999),
            $show('pages', 0),
            $show('tt_content', 1),
            $show('tt_content', 2),
            $show('tt_content', 8),
            $show('tt_content', 9),
            $show('tt_content', 43),
            $show('tt_content', 20),
            $show('tt_content', 53),
            $show('tt_content', 90),
            $show('tt_content', 110),
            $show('tt_content', 111),
            $show('tt_content', 112),
            $show('sys_category', 1),
            $show('sys_category', 3),
            $show('sys_category', 27),
            $show('backend_layout', 1),
            $show('be_users', 2),
            $show('be_groups', 1),
            $show('sys_file_storage', 1),
            $show('sys_filemounts', 1),
            $show('sys_file_metadata', 1),
            $show('sys_file_reference', 1),
            $show('sys_file', 1),
            $show('_FILE', '1:/user_upload/image.jpg'),
            $show('_FILE', '1:/user_upload/logo.png'),
            $show('_FILE', '1:/user_upload/photo.gif'),
            $show('_FILE', '1:/user_upload/notes.txt'),
            $show('_FILE', '1:/user_upload/sound.mp3'),
            $show('_FILE', '1:/user_upload/missing.txt'),
            $show('_FILE', '1:/documents/manual.txt'),
            $show('_FOLDER', '1:/user_upload/'),
            $show('_FOLDER', '1:/'),
            $show('tx_unknown', 1),
            $records(1),
            $page('/record/info', 'table=tt_content&uid=3' . $returnUrl(1)),
            $process(['data' => ['tt_content' => ['NEW1a2b' => ['pid' => '1', 'CType' => 'header', 'header' => 'Created now']]]]),
            $show('tt_content', 113),
        ])];
        yield 'information editor' => [array_merge($start('editor'), [
            $show('pages', 1),
            $show('pages', 9),
            $show('tt_content', 1),
            $show('tt_content', 90),
            $show('tt_content', 110),
            $show('sys_category', 1),
            $show('sys_category', 3),
            $show('backend_layout', 1),
            $show('be_users', 1),
            $show('sys_file_metadata', 1),
            $show('_FILE', '1:/user_upload/image.jpg'),
            $show('_FILE', '1:/documents/manual.txt'),
            $show('_FOLDER', '1:/user_upload/'),
            $show('_FOLDER', '1:/documents/'),
        ])];

        yield 'information access editor' => [array_merge($start('editor'), [
            $show('sys_file_collection', 1),
            $show('sys_filemounts', 1),
            $show('pages', 30),
            $show('pages', 31),
            $show('pages', 36),
            $show('pages', 33),
            $show('tt_content', 130),
            $show('tt_content', 131),
            $show('tt_content', 133),
            $show('sys_category', 40),
            $show('sys_category', 1),
            $show('sys_file_metadata', 1),
            $show('tt_content', 135),
            $show('pages', 1),
            $show('_FILE', '1:/private/secret.txt'),
            $show('_FOLDER', '1:/private/'),
            $show('_FILE', '1:/documents/manual.txt'),
        ])];
        yield 'information access reader' => [array_merge($start('reader'), [
            $show('_FILE', '1:/user_upload/image.jpg'),
            $show('sys_category', 1),
            $show('tt_content', 1),
            $show('pages', 1),
            $show('sys_filemounts', 1),
        ])];
        yield 'information access nofiles' => [array_merge($start('nofiles'), [
            $show('_FILE', '1:/user_upload/image.jpg'),
            $show('_FOLDER', '1:/user_upload/'),
            $show('tt_content', 1),
        ])];

        $history = static fn(array|string $parameters, ?array $body = null): array => $page('/record/history', $parameters, $body);
        $rollback = static fn(string $element, int $entry, string $fields): array => $history(['element' => $element, 'historyEntry' => $entry], ['rollbackFields' => $fields]);
        $update = static fn(string $table, int $uid, array $fields): array => $process(['data' => [$table => [$uid => $fields]]]);
        $command = static fn(string $table, int $uid, array $command): array => $process(['cmd' => [$table => [$uid => $command]]]);
        yield 'history admin' => [array_merge($start('admin'), [
            $history(['element' => 'tt_content:2']),
            $history(['element' => 'tt_content:2', 'historyEntry' => 2]),
            $history(['element' => 'tt_content:111']),
            $history(['element' => 'tt_content:3']),
            $history(['element' => 'pages:1']),
            $history(['element' => 'be_users:1']),
            $history(['element' => 'not an element']),
            $history([]),
            $history(['historyEntry' => 3]),
            // 14 to 25
            $update('tt_content', 1, ['header' => 'Welcome <b>back</b> & again', 'bodytext' => '<p>Hello <strong>new</strong> world &amp; old friends.</p>', 'hidden' => '1', 'starttime' => '1800000000']),
            $update('tt_content', 1, ['header' => 'Welcome home', 'colPos' => '1']),
            $command('tt_content', 4, ['move' => '-1']),
            $command('tt_content', 5, ['move' => '6']),
            $command('tt_content', 7, ['delete' => '1']),
            $update('tt_content', 110, ['categories' => '2,3', 'header_link' => 't3://page?uid=5', 'CType' => 'text']),
            $process(['data' => ['tt_content' => ['NEW1a2b' => ['pid' => '1', 'CType' => 'header', 'header' => 'Created']]]]),
            $update('pages', 4, ['title' => 'Translated page', 'doktype' => '254']),
            $command('sys_category', 4, ['delete' => '1']),
            $command('pages', 13, ['move' => '6']),
            $records(1),
            $history('element=tt_content%3A1' . $returnUrl(1)),
            $history('element=tt_content%3A1&historyEntry=14' . $returnUrl(1)),
            $history(['element' => 'tt_content:1', 'historyEntry' => 15]),
            $history(['element' => 'tt_content:4', 'historyEntry' => 16]),
            $history(['element' => 'tt_content:5', 'historyEntry' => 17]),
            $history(['element' => 'tt_content:7', 'historyEntry' => 18]),
            $history(['element' => 'tt_content:110', 'historyEntry' => 19]),
            $history(['element' => 'tt_content:113', 'historyEntry' => 20]),
            $history(['element' => 'pages:1']),
            $history(['element' => 'pages:1', 'historyEntry' => 14]),
            $history(['element' => 'pages:4']),
            $history(['element' => 'pages:15']),
            $history(['element' => 'pages:1'], ['settings' => ['maxSteps' => '10', 'showDiff' => '0', 'showSubElements' => '1']]),
            $history(['element' => 'pages:1', 'historyEntry' => 14]),
            $history(['element' => 'pages:1'], ['settings' => ['maxSteps' => '20', 'showDiff' => '1', 'showSubElements' => '0']]),
            $history(['element' => 'pages:1'], ['settings' => ['maxSteps' => '20', 'showDiff' => '1', 'showSubElements' => '1']]),
            // the rollback of a field, of a record, of a move, of a deletion, of a creation
            $rollback('tt_content:1', 14, 'tt_content:1:header'),
            $history(['element' => 'tt_content:1']),
            $rollback('tt_content:1', 14, 'tt_content:1'),
            $rollback('tt_content:4', 16, 'tt_content:4'),
            $rollback('tt_content:5', 17, 'tt_content:5'),
            $rollback('tt_content:7', 18, 'tt_content:7'),
            $rollback('tt_content:110', 19, 'tt_content:110:categories'),
            $rollback('tt_content:113', 20, 'tt_content:113'),
            $history(['element' => 'tt_content:113']),
            $rollback('pages:4', 21, 'pages:4'),
            $rollback('tt_content:1', 14, 'tt_content:1:unknown'),
            $update('tt_content', 3, ['header' => 'All of it']),
            $command('tt_content', 6, ['delete' => '1']),
            $command('tt_content', 8, ['move' => '1']),
            $process(['data' => ['tt_content' => ['NEW3c4d' => ['pid' => '1', 'CType' => 'header', 'header' => 'Created and removed']]]]),
            $update('pages', 1, ['title' => 'Home changed']),
            $history(['element' => 'pages:1']),
            $history(['element' => 'pages:1', 'historyEntry' => 34]),
            $rollback('pages:1', 34, 'ALL'),
            $history(['element' => 'tt_content:999']),
            $history(['element' => 'pages:999']),
            $history(['element' => 'tx_unknown:1']),
        ])];
        yield 'history editor' => [array_merge($start('editor'), [
            $update('tt_content', 1, ['header' => 'Changed by the editor', 'hidden' => '1']),
            $update('pages', 4, ['title' => 'Renamed by the editor']),
            $command('tt_content', 4, ['move' => '-1']),
            $command('tt_content', 7, ['delete' => '1']),
            $command('tt_content', 3, ['delete' => '1']),
            $history(['element' => 'tt_content:1']),
            $history(['element' => 'tt_content:2']),
            $history(['element' => 'tt_content:1', 'historyEntry' => 14]),
            $history(['element' => 'pages:1']),
            $history(['element' => 'pages:1', 'historyEntry' => 14]),
            $history(['element' => 'pages:9']),
            $history(['element' => 'tt_content:90']),
            $history(['element' => 'pages:8']),
            $history(['element' => 'tt_content:80']),
            $history(['element' => 'be_users:1']),
            $history(['element' => 'pages:4']),
            $rollback('tt_content:1', 14, 'tt_content:1'),
            $rollback('tt_content:4', 16, 'tt_content:4'),
            $rollback('tt_content:3', 17, 'tt_content:3'),
            $rollback('tt_content:2', 1, 'tt_content:2:subheader'),
            $rollback('pages:1', 14, 'ALL'),
        ])];
        $accessElements = ['pages:30', 'pages:36', 'pages:31', 'pages:32', 'pages:33', 'pages:34', 'pages:35', 'tt_content:130', 'tt_content:131', 'tt_content:133', 'tt_content:134', 'tt_content:90', 'pages:9', 'pages:8', 'tt_content:80', 'sys_category:40', 'sys_category:1', 'sys_file_metadata:1', 'sys_file_collection:1', 'be_users:1', 'sys_filemounts:1', 'sys_category:0', 'tt_content:12'];
        $accessHistory = array_map(static fn(string $element): array => $history(['element' => $element]), $accessElements);
        // one modification per element, in the order of the elements after the 13 entries of setUp()
        $accessRollbacks = array_map(static fn(int $index): array => $rollback($accessElements[$index], 14 + $index, $accessElements[$index]), array_keys($accessElements));
        yield 'history access editor' => [array_merge($start('editor'), $accessHistory, [
            $history(['historyEntry' => 14]),
            $history(['element' => 'pages:1']),
        ], $accessRollbacks), [], $accessElements];
        yield 'history access reader' => [array_merge($start('reader'), [
            $history(['element' => 'pages:6']),
            $history(['element' => 'pages:30']),
            $history(['element' => 'pages:36']),
            $history(['element' => 'sys_filemounts:1']),
            $history(['element' => 'sys_category:1']),
            $history(['element' => 'tt_content:80']),
            $rollback('pages:8', 27, 'pages:8'),
            $rollback('tt_content:80', 28, 'tt_content:80'),
        ]), [], $accessElements];
        yield 'history access admin' => [array_merge($start('admin'), [
            $history(['element' => 'pages:8']),
            $history(['element' => 'tt_content:80']),
            $history(['element' => 'pages:30']),
            $history(['element' => 'pages:33']),
            $history(['element' => 'sys_category:40']),
            $history(['element' => 'sys_file_collection:1']),
            $history(['element' => 'tt_content:12']),
        ]), [], $accessElements];
    }

    protected function setUp(): void
    {
        parent::setUp();
        $this->importCSVDataSet(__DIR__ . '/ModulesFixtures/modules.csv');
        $this->importCSVDataSet(__DIR__ . '/RecordPagesFixtures/records.csv');
        if (is_dir($this->sitesPath())) {
            chmod($this->sitesPath(), 0775);
            foreach (scandir($this->sitesPath()) as $entry) {
                if (str_starts_with($entry, 'autogenerated-') || $entry === 'existing') {
                    GeneralUtility::rmdir($this->sitesPath() . '/' . $entry, true);
                }
            }
        }
        $this->writeSiteConfiguration(
            'records',
            $this->buildSiteConfiguration(1, '/'),
            [
                $this->buildDefaultLanguageConfiguration('EN', '/'),
                $this->buildLanguageConfiguration('DE', '/de/', ['EN']),
                $this->buildLanguageConfiguration('FR', '/fr/', ['EN']),
            ],
        );
        GeneralUtility::rmdir($this->instancePath . '/fileadmin', true);
        GeneralUtility::rmdir($this->instancePath . '/typo3temp/assets/_processed_', true);
        GeneralUtility::mkdir_deep($this->instancePath . '/fileadmin');
        foreach (self::FOLDERS as $folder) {
            GeneralUtility::mkdir_deep($this->instancePath . '/' . $folder);
        }
        foreach (self::FILES as $file => $content) {
            GeneralUtility::mkdir_deep(dirname($this->instancePath . '/' . $file));
            file_put_contents($this->instancePath . '/' . $file, self::content($content));
        }
        $paths = [];
        $iterator = new \RecursiveIteratorIterator(
            new \RecursiveDirectoryIterator($this->instancePath . '/fileadmin', \FilesystemIterator::SKIP_DOTS),
            \RecursiveIteratorIterator::CHILD_FIRST
        );
        foreach ($iterator as $path) {
            $paths[] = $path->getPathname();
        }
        $paths[] = $this->instancePath . '/fileadmin';
        foreach ($paths as $path) {
            touch($path, self::MTIME);
        }
        clearstatcache();
        // index the files in their order, the metadata of the first image has texts
        $storage = $this->get(StorageRepository::class)->findByUid(1);
        foreach (array_keys(self::FILES) as $file) {
            $storage->getFile(substr($file, strlen('fileadmin')));
        }
        $connectionPool = $this->get(ConnectionPool::class);
        $connectionPool->getConnectionForTable('sys_file_metadata')->update(
            'sys_file_metadata',
            ['title' => 'Title of the image', 'alternative' => 'Alternative of the image', 'description' => 'Description of the image'],
            ['file' => 1]
        );
        foreach (self::REFERENCES as $reference) {
            $connectionPool->getConnectionForTable('sys_file_reference')->insert('sys_file_reference', $reference + ['tstamp' => 1700000000, 'crdate' => 1700000000]);
        }
        $connection = $connectionPool->getConnectionForTable('tt_content');
        $sheets = [
            'sDEF' => ['settings.showForgotPassword' => '1', 'settings.pages' => '6'],
            's_redirect' => ['settings.redirectMode' => 'login'],
        ];
        $connection->update('tt_content', ['pi_flexform' => self::flexForm($sheets)], ['uid' => 111]);
        $connection->update('pages', ['editlock' => 1], ['uid' => 8]);
        $connection->update('sys_file', ['missing' => 1], ['name' => 'missing.txt']);
        $connection->update('be_groups', [
            'tables_select' => 'pages,tt_content,sys_category,backend_layout,sys_file,sys_file_reference,sys_file_metadata',
            'tables_modify' => 'pages,tt_content,sys_category,sys_file_reference,sys_file_metadata',
            'file_mountpoints' => '1',
            'file_permissions' => 'readFolder,writeFolder,readFile,writeFile',
            // the last one is gone
            'mfa_providers' => 'totp,recovery-codes,gone',
        ], ['uid' => 1]);
        $previousSheets = ['sDEF' => ['settings.showForgotPassword' => '0']];
        $change = static fn(array $old, array $new): string => json_encode(['oldRecord' => $old, 'newRecord' => $new]);
        foreach ([
            [1, 'BE', 1, 0, 2, 'tt_content', json_encode(['uid' => 2, 'pid' => 1, 'header' => 'Text'])],
            [2, 'BE', 2, 1, 2, 'tt_content', $change(['header' => 'Text', 'l18n_diffsource' => ''], ['header' => 'Text & media', 'l18n_diffsource' => '{"header":""}'])],
            [2, 'BE', 99, 0, 2, 'tt_content', $change(['subheader' => ''], ['subheader' => 'A subheader'])],
            [2, 'FE', 7, 0, 2, 'tt_content', $change(['bodytext' => "<p>Some <b>old</b> text.</p>\r\n<p>Second</p>"], ['bodytext' => '<p>More text.</p>'])],
            [2, '', 0, 0, 2, 'tt_content', serialize(['oldRecord' => ['header' => 'Text & media'], 'newRecord' => ['header' => 'Text & media']])],
            [5, 'BE', 1, 0, 2, 'tt_content', null],
            [6, 'BE', 1, 0, 2, 'tt_content', json_encode(['current' => 0, 'next' => -10, 'comment' => ' Please check '])],
            [7, 'BE', 1, 0, 2, 'tt_content', $change(['header_layout' => 0], ['header_layout' => 2])],
            [2, 'BE', 1, 0, 2, 'tt_content', $change(['header' => 'In a workspace'], ['header' => 'Hidden change']), 1],
            [1, 'BE', 2, 0, 1, 'tt_content', json_encode(['uid' => 1])],
            [1, 'BE', 1, 0, 1, 'pages', json_encode(['uid' => 1])],
            [4, 'BE', 1, 0, 112, 'tt_content', null],
            [2, 'BE', 1, 0, 111, 'tt_content', $change(['pi_flexform' => self::flexForm($previousSheets)], ['pi_flexform' => self::flexForm($sheets)])],
        ] as $index => $history) {
            $connection->insert('sys_history', [
                'tstamp' => 1700000000 + $index * 40000,
                'actiontype' => $history[0],
                'usertype' => $history[1],
                'userid' => $history[2],
                'originaluserid' => $history[3],
                'recuid' => $history[4],
                'tablename' => $history[5],
                'history_data' => $history[6],
                'workspace' => $history[7] ?? 0,
            ]);
        }
        $this->get(ReferenceIndex::class)->updateIndex(false);
    }

    private function sitesPath(): string
    {
        return $this->instancePath . '/typo3conf/sites';
    }

    /**
     * The site configurations: content by path below `typo3conf/sites`.
     */
    private function siteFiles(): array
    {
        $files = [];
        $iterator = new \RecursiveIteratorIterator(new \RecursiveDirectoryIterator($this->sitesPath(), \FilesystemIterator::SKIP_DOTS));
        foreach ($iterator as $file) {
            $files[substr($file->getPathname(), strlen($this->sitesPath()) + 1)] = file_get_contents($file->getPathname());
        }
        ksort($files);
        return $files;
    }

    private function setCli(bool $cli): void
    {
        Environment::initialize(
            Environment::getContext(),
            $cli,
            Environment::isComposerMode(),
            Environment::getProjectPath(),
            Environment::getPublicPath(),
            Environment::getVarPath(),
            Environment::getConfigPath(),
            Environment::getCurrentScript(),
            Environment::isWindows() ? 'WINDOWS' : 'UNIX'
        );
    }

    /**
     * Adds the pages and users of access.csv and a changed title to the history of each element.
     */
    private function importAccessData(array $changedElements): void
    {
        $this->importCSVDataSet(__DIR__ . '/RecordPagesFixtures/access.csv');
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('sys_history');
        $connection->update('be_groups', ['file_mountpoints' => '1,2'], ['uid' => 1]);
        // the reader is in no group of the pages
        $connection->executeStatement('UPDATE pages SET perms_everybody = 1 WHERE uid < 20 OR uid = 36');
        foreach ($changedElements as $index => $element) {
            [$table, $uid] = explode(':', $element);
            $label = ['tt_content' => 'header', 'be_users' => 'realName'][$table] ?? 'title';
            $connection->insert('sys_history', [
                'tstamp' => 1700600000 + $index * 100,
                'actiontype' => 2,
                'usertype' => 'BE',
                'userid' => 1,
                'recuid' => (int)$uid,
                'tablename' => $table,
                'history_data' => json_encode(['oldRecord' => [$label => 'Before the change'], 'newRecord' => [$label => 'After the change']]),
            ]);
        }
        $this->get(ReferenceIndex::class)->updateIndex(false);
    }

    /**
     * @param array<string, array<string, string>> $sheets
     */
    private static function flexForm(array $sheets): string
    {
        $xml = '';
        foreach ($sheets as $sheet => $fields) {
            $xml .= '<sheet index="' . $sheet . '"><language index="lDEF">';
            foreach ($fields as $field => $value) {
                $xml .= '<field index="' . $field . '"><value index="vDEF">' . $value . '</value></field>';
            }
            $xml .= '</language></sheet>';
        }
        return sprintf(self::FLEX_FORM, $xml);
    }

    private static function content(string $content): string
    {
        if (str_starts_with($content, '@')) {
            return (string)file_get_contents(ORIGINAL_ROOT . substr($content, 1));
        }
        return $content;
    }

    #[DataProvider('scenarios')]
    #[Test]
    public function record(array $steps, array $tsConfig = [], array $changedElements = []): void
    {
        if (str_contains((string)$this->dataName(), ' access ')) {
            $this->importAccessData($changedElements);
        }
        $this->scenarioStart = time();
        $scenario = (string)$this->dataName();
        if ($scenario === 'sites existing') {
            $this->writeSiteConfiguration('existing', $this->buildSiteConfiguration(20, '/existing/'), [$this->buildDefaultLanguageConfiguration('EN', '/')]);
        } elseif ($scenario === 'sites blocked') {
            file_put_contents($this->sitesPath() . '/autogenerated-20-' . md5('20'), '');
        } elseif ($scenario === 'sites readonly') {
            chmod($this->sitesPath(), 0555);
        }
        $siteFiles = $this->siteFiles();
        self::$languageDomainCacheBust = $this->get(PackageDependentCacheIdentifier::class)
            ->withAdditionalHashedIdentifier('JavaScriptLanguageDomain')->toString();
        $this->get(CacheManager::class)->getCache('ratelimiter')->flush();
        $hash = GeneralUtility::makeInstance(PasswordHashFactory::class)->getDefaultHashInstance('BE')->getHashedPassword(self::PASSWORD);
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('be_users');
        $connection->update('be_users', ['password' => $hash], ['deleted' => 0]);
        foreach ($tsConfig as $username => $typoScript) {
            $connection->update('be_users', ['TSconfig' => $typoScript], ['username' => $username]);
        }

        $database = $this->databaseContents();
        $files = $this->fileSystem();
        $jar = [];
        $recorded = [];
        $bodies = [];
        $locations = [];
        $previousTables = [];
        foreach ($steps as $step) {
            [$method, $url] = $step;
            $options = $step[2] ?? [];
            $template = [
                'url' => $url,
                'body' => $options['body'] ?? null,
            ];
            $body = $this->resolvePlaceholders($options['body'] ?? null, $bodies, $locations);
            $url = $this->resolvePlaceholders($url, $bodies, $locations);
            $request = [
                'method' => $method,
                'url' => $url,
                'headers' => $options['headers'] ?? [],
                'server' => [],
                'cookies' => $jar,
                'body' => $body,
                'template' => $template,
                'compare' => $options['compare'] ?? true,
            ];
            $this->setCli($scenario !== 'sites web');
            try {
                $response = $this->executeRequest($request);
            } finally {
                $this->setCli(true);
            }
            $jar = $this->updateJar($jar, $response['headers']['Set-Cookie'] ?? []);
            $location = implode("\n", $response['headers']['location'] ?? []);
            $bodies[] = $response['body'] . "\n" . $location;
            if ($location !== '') {
                $locations[] = $location;
            }
            $tables = $this->observedTables();
            $recorded[] = [
                'request' => $request,
                'response' => $response,
                'database' => array_filter(
                    $tables,
                    static fn(array $rows, string $table): bool => !isset($previousTables[$table]) || $previousTables[$table] !== $rows,
                    ARRAY_FILTER_USE_BOTH
                ),
            ] + (str_starts_with($scenario, 'sites ') ? ['siteFiles' => $this->siteFiles()] : []);
            $previousTables = $tables;
        }

        self::$scenarios[$this->dataName()] = [
            'tsConfig' => $tsConfig,
            'database' => $database,
            'files' => $files,
            'siteFiles' => $siteFiles,
            'steps' => $recorded,
        ];
        self::$environment = $this->environment();
        self::assertTrue(true);
    }

    public static function tearDownAfterClass(): void
    {
        parent::tearDownAfterClass();
        $root = rtrim(ORIGINAL_ROOT, '/');
        foreach (self::FIXTURES as $prefix => $fixture) {
            $scenarios = array_filter(self::$scenarios, static fn(string $name): bool => str_starts_with($name, $prefix . ' '), ARRAY_FILTER_USE_KEY);
            $json = json_encode(
                ['environment' => self::$environment, 'scenarios' => $scenarios],
                JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PARTIAL_OUTPUT_ON_ERROR
            );
            $json = str_replace([Environment::getProjectPath(), $root], ['/instance', '/repository'], $json);
            file_put_contents(__DIR__ . '/../tests/fixtures/' . $fixture, $json . "\n");
        }
    }

    /**
     * Resolves the placeholders of a request template, in values and keys.
     */
    private function resolvePlaceholders(mixed $value, array $bodies, array $locations): mixed
    {
        if (is_array($value)) {
            $resolved = [];
            foreach ($value as $key => $item) {
                $key = is_string($key) ? $this->resolvePlaceholders($key, $bodies, $locations) : $key;
                $resolved[$key] = $this->resolvePlaceholders($item, $bodies, $locations);
            }
            return $resolved;
        }
        if (!is_string($value)) {
            return $value;
        }
        $value = str_replace('{languageDomainCacheBust}', self::$languageDomainCacheBust, $value);
        return preg_replace_callback('/\\{(requestToken|token:[^}]+|location|new:[a-z_]+)\\}/', static function (array $placeholder) use ($bodies, $locations): string {
            $name = $placeholder[1];
            if ($name === 'location') {
                return (string)end($locations);
            }
            if ($name === 'requestToken') {
                $pattern = '/(?:name="__RequestToken" value="|"requestToken":")([^"]*)"/';
            } elseif (str_starts_with($name, 'new:')) {
                $pattern = '/data\[' . preg_quote(substr($name, 4), '/') . '\]\[(NEW[0-9a-zA-Z]+)\]/';
            } else {
                $pattern = '#' . str_replace('/', '\\\\?/', preg_quote(substr($name, 6), '#')) . '\\?token=([0-9a-f]+)#';
            }
            foreach (array_reverse($bodies) as $body) {
                if (preg_match($pattern, $body, $matches)) {
                    return $matches[1];
                }
            }
            return '';
        }, $value);
    }

    /**
     * Runs one request through the entry point of `index.php` with a fresh container.
     */
    private function executeRequest(array $request): array
    {
        $uri = new \TYPO3\CMS\Core\Http\Uri($request['url']);
        $query = [];
        parse_str($uri->getQuery(), $query);
        $server = self::serverParams($request);
        FrameworkState::push();
        FrameworkState::reset();
        unset($GLOBALS['LANG'], $GLOBALS['BE_USER']);
        $GLOBALS['_SERVER'] = $server + $GLOBALS['_SERVER'];
        try {
            $container = Bootstrap::init(ClassLoadingInformation::getClassLoader());
            $time = time();
            $GLOBALS['EXEC_TIME'] = $time;
            $GLOBALS['SIM_EXEC_TIME'] = $time;
            $GLOBALS['ACCESS_TIME'] = $time - $time % 60;
            $GLOBALS['SIM_ACCESS_TIME'] = $GLOBALS['ACCESS_TIME'];
            $requestId = $container->get(RequestId::class);
            $globals = [
                'execTime' => $time,
                'requestId' => [
                    'long' => $requestId->long,
                    'short' => $requestId->short,
                    'microtime' => $requestId->microtime,
                    'nonce' => $requestId->nonce->value,
                ],
            ];
            $serverRequest = (new ServerRequest($uri, $request['method'], 'php://input', $request['headers'], $server))
                ->withCookieParams($request['cookies'])
                ->withQueryParams($query)
                ->withAttribute('typo3.testing.context', new InternalRequestContext());
            if ($request['body'] !== null) {
                $serverRequest = $serverRequest->withParsedBody($request['body']);
            }
            try {
                $response = $container->get(Application::class)->handle($serverRequest);
            } catch (StatusException $exception) {
                $response = $this->productionExceptionHandlerOutput($exception);
            } catch (\Throwable $exception) {
                $response = [
                    'status' => 500,
                    'headers' => [],
                    'body' => '',
                    'exception' => ['class' => get_class($exception), 'code' => $exception->getCode(), 'message' => $exception->getMessage()],
                ];
            }
            $globals['timeAfter'] = time();
        } finally {
            while (ob_get_level() > 1) {
                ob_end_clean();
            }
            FrameworkState::pop();
        }
        clearstatcache();
        if (is_array($response)) {
            return $response + ['globals' => $globals];
        }
        return [
            'status' => $response->getStatusCode(),
            'headers' => $response->getHeaders(),
            'body' => (string)$response->getBody(),
            'globals' => $globals,
        ];
    }

    /**
     * The server parameters a web server sets for the request (`$_SERVER`).
     */
    private static function serverParams(array $request): array
    {
        $uri = new \TYPO3\CMS\Core\Http\Uri($request['url']);
        $https = $uri->getScheme() === 'https';
        $host = $uri->getHost() . ($uri->getPort() !== null ? ':' . $uri->getPort() : '');
        $server = [
            'DOCUMENT_ROOT' => Environment::getPublicPath(),
            'HTTP_HOST' => $host,
            'SERVER_NAME' => $uri->getHost(),
            'SERVER_PORT' => (string)($uri->getPort() ?? ($https ? 443 : 80)),
            'SERVER_ADDR' => '127.0.0.1',
            'REMOTE_ADDR' => '127.0.0.1',
            'SCRIPT_NAME' => '/index.php',
            'SCRIPT_FILENAME' => Environment::getPublicPath() . '/index.php',
            'PHP_SELF' => '/index.php',
            'QUERY_STRING' => $uri->getQuery(),
            'REQUEST_URI' => $uri->getPath() . ($uri->getQuery() !== '' ? '?' . $uri->getQuery() : ''),
            'REQUEST_METHOD' => $request['method'],
            'HTTPS' => $https ? 'on' : 'off',
        ];
        foreach ($request['headers'] as $name => $value) {
            $server['HTTP_' . strtoupper(str_replace('-', '_', $name))] = $value;
        }
        return $request['server'] + $server;
    }

    private function productionExceptionHandlerOutput(StatusException $exception): array
    {
        $status = 500;
        foreach ($exception->getStatusHeaders() as $header) {
            if (preg_match('/^HTTP\/[\d.]+\s+(\d{3})/', $header, $matches)) {
                $status = (int)$matches[1];
                break;
            }
        }
        return [
            'status' => $status,
            'headers' => ['Content-Type' => ['text/html; charset=UTF-8']],
            'body' => GeneralUtility::makeInstance(ErrorPageController::class)->errorAction(
                $exception->getTitle(),
                $exception->getMessage(),
                $exception->getCode(),
                $status
            ),
            'exception' => ['class' => get_class($exception), 'code' => $exception->getCode()],
        ];
    }

    private function updateJar(array $jar, array $setCookies): array
    {
        foreach ($setCookies as $setCookie) {
            $parts = explode(';', $setCookie);
            [$name, $value] = explode('=', array_shift($parts), 2) + [1 => ''];
            $expired = $value === 'deleted';
            foreach ($parts as $part) {
                if (strcasecmp(trim($part), 'Max-Age=0') === 0) {
                    $expired = true;
                }
            }
            if ($expired) {
                unset($jar[$name]);
            } else {
                $jar[$name] = urldecode($value);
            }
        }
        return $jar;
    }

    /**
     * The observed tables; the file times FAL stores (`creation_date` is the inode change time,
     * `modification_date` of files written by a request the time of the request) are replaced
     * by markers.
     */
    private function observedTables(): array
    {
        $connection = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
        $tables = [];
        foreach (self::OBSERVED_TABLES as $table => [$columns, $order]) {
            $rows = $connection
                ->executeQuery('SELECT ' . $columns . ' FROM ' . $table . ' ORDER BY ' . $order)
                ->fetchAllAssociative();
            if ($table === 'sys_file') {
                foreach ($rows as &$row) {
                    $row['creation_date'] = (int)$row['creation_date'] > 0 ? '@ctime' : $row['creation_date'];
                    $row['modification_date'] = (int)$row['modification_date'] >= $this->scenarioStart - 60 ? '@mtime' : $row['modification_date'];
                }
                unset($row);
            }
            $tables[$table] = $rows;
        }
        return $tables;
    }

    /**
     * The files and folders of `fileadmin/` and of the processing folder of the fallback storage:
     * type, size and SHA1 of the files, the modification time of both.
     */
    private function fileSystem(): array
    {
        clearstatcache();
        $entries = [];
        foreach (['fileadmin', 'typo3temp/assets/_processed_'] as $root) {
            $directory = $this->instancePath . '/' . $root;
            if (!is_dir($directory)) {
                continue;
            }
            $entries[$root] = ['type' => 'dir', 'mtime' => filemtime($directory)];
            $iterator = new \RecursiveIteratorIterator(
                new \RecursiveDirectoryIterator($directory, \FilesystemIterator::SKIP_DOTS),
                \RecursiveIteratorIterator::SELF_FIRST
            );
            foreach ($iterator as $path) {
                $relative = $root . '/' . substr($path->getPathname(), strlen($directory) + 1);
                if ($path->isDir()) {
                    $entries[$relative] = ['type' => 'dir', 'mtime' => $path->getMTime()];
                } else {
                    $content = (string)file_get_contents($path->getPathname());
                    $entries[$relative] = [
                        'type' => 'file',
                        'mtime' => $path->getMTime(),
                        'size' => strlen($content),
                        'sha1' => sha1($content),
                    ];
                    if (strlen($content) <= 65536) {
                        $entries[$relative]['content'] = base64_encode($content);
                    }
                }
            }
        }
        ksort($entries, SORT_STRING);
        return $entries;
    }

    private function databaseContents(): array
    {
        $connection = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
        $contents = [];
        foreach ($connection->createSchemaManager()->listTableNames() as $table) {
            if (str_starts_with($table, 'cache_')) {
                continue;
            }
            $queryBuilder = $connection->createQueryBuilder();
            $queryBuilder->getRestrictions()->removeAll();
            $rows = $queryBuilder->select('*')->from($table)->executeQuery()->fetchAllAssociative();
            if ($rows !== []) {
                $contents[$table] = $rows;
            }
        }
        return $contents;
    }

    /**
     * The merged `Configuration/Backend/Modules.php` of the active packages, as the
     * `backend.modules` service collects them.
     */
    public static function moduleConfigurations(PackageManager $packageManager): array
    {
        $modules = [];
        foreach ($packageManager->getActivePackages() as $package) {
            $file = $package->getPackagePath() . 'Configuration/Backend/Modules.php';
            if (!is_file($file)) {
                continue;
            }
            $definitions = require $file;
            if (!is_array($definitions)) {
                continue;
            }
            foreach ($definitions as &$definition) {
                $definition['packageName'] = $package->getValueFromComposerManifest('name');
                $definition['absolutePackagePath'] = $package->getPackagePath();
            }
            unset($definition);
            $modules = array_merge($modules, $definitions);
        }
        return json_decode(json_encode($modules, JSON_PARTIAL_OUTPUT_ON_ERROR), true);
    }

    /**
     * What the system information toolbar item reads of PHP and the database.
     */
    public static function systemInformation(): array
    {
        $debuggers = [];
        foreach (['xdebug', 'Zend Debugger'] as $debugger) {
            if (extension_loaded($debugger)) {
                $debuggers[] = sprintf('%s %s', $debugger, phpversion($debugger) ?: '');
            }
        }
        $databases = [];
        $connectionPool = GeneralUtility::makeInstance(ConnectionPool::class);
        foreach ($connectionPool->getConnectionNames() as $connectionName) {
            $databases[$connectionName] = $connectionPool->getConnectionByName($connectionName)->getPlatformServerVersion();
        }
        return [
            'phpVersion' => PHP_VERSION,
            'operatingSystem' => PHP_OS . ' ' . php_uname('r'),
            'operatingSystemFamily' => PHP_OS_FAMILY,
            'webServer' => $_SERVER['SERVER_SOFTWARE'] ?? '',
            'debuggers' => $debuggers,
            'databases' => $databases,
            'composerMode' => Environment::isComposerMode(),
            'timezone' => date_default_timezone_get(),
        ];
    }

    private function environment(): array
    {
        $packages = [];
        foreach ($this->get(PackageManager::class)->getActivePackages() as $package) {
            $javaScriptModules = $package->getPackagePath() . 'Configuration/JavaScriptModules.php';
            $packages[] = [
                'key' => $package->getPackageKey(),
                'composerName' => $package->getValueFromComposerManifest('name'),
                'version' => $package->getPackageMetaData()->getVersion(),
                'path' => $package->getPackagePath(),
                'realPath' => realpath($package->getPackagePath()) . '/',
                'javaScriptModules' => is_file($javaScriptModules) ? require $javaScriptModules : null,
            ];
        }
        $connection = $this->get(ConnectionPool::class)->getConnectionByName(ConnectionPool::DEFAULT_CONNECTION_NAME);
        $schema = \TYPO3\CMS\RustOracle\Schema\StoredSchema::statements($connection);
        $routes = [];
        foreach ($this->get(Router::class)->getRoutes() as $identifier => $route) {
            $options = $route->getOptions();
            unset($options['compiler_class'], $options['utf8'], $options['absolutePackagePath']);
            if (($options['module'] ?? null) instanceof ModuleInterface) {
                $options['module'] = $options['module']->getIdentifier();
            }
            $routes[$identifier] = [
                'path' => $route->getPath(),
                'methods' => $route->getMethods(),
                'options' => json_decode(json_encode($options, JSON_PARTIAL_OUTPUT_ON_ERROR), true),
            ];
        }
        $resolver = $this->get(MiddlewareStackResolver::class);
        $importMap = $this->get(ImportMapFactory::class)->create();
        $importMaps = (new \ReflectionMethod($importMap, 'getImportMaps'))->invoke($importMap);
        $cacheIdentifier = $this->get(PackageDependentCacheIdentifier::class);
        return [
            'projectPath' => Environment::getProjectPath(),
            'publicPath' => Environment::getPublicPath(),
            'labelsPath' => Environment::getLabelsPath(),
            'context' => (string)Environment::getContext(),
            'packages' => $packages,
            'schema' => $schema,
            'middlewares' => [
                'core' => array_keys($resolver->resolve('core')->getArrayCopy()),
                'backend' => array_keys($resolver->resolve('backend')->getArrayCopy()),
                'frontend' => array_keys($resolver->resolve('frontend')->getArrayCopy()),
            ],
            'routes' => $routes,
            'modules' => self::moduleConfigurations($this->get(PackageManager::class)),
            'systemInformation' => self::systemInformation(),
            'sites' => ['records' => file_get_contents($this->instancePath . '/typo3conf/sites/records/config.yaml')],
            'mtime' => self::MTIME,
            'backendIconsCacheIdentifier' => $this->get(IconRegistry::class)->getBackendIconsCacheIdentifier(),
            'javaScriptLanguageDomainCacheIdentifier' => $cacheIdentifier->withAdditionalHashedIdentifier('JavaScriptLanguageDomain')->toString(),
            'importMaps' => $importMaps,
            'tca' => $GLOBALS['TCA'],
            'confVars' => [
                'FE' => $GLOBALS['TYPO3_CONF_VARS']['FE'],
                'BE' => $GLOBALS['TYPO3_CONF_VARS']['BE'],
                'SYS' => $GLOBALS['TYPO3_CONF_VARS']['SYS'],
                'GFX' => $GLOBALS['TYPO3_CONF_VARS']['GFX'],
                'EXTENSIONS' => $GLOBALS['TYPO3_CONF_VARS']['EXTENSIONS'] ?? [],
                'EXTCONF' => ['backend' => $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['backend'] ?? []],
                'LANG' => $GLOBALS['TYPO3_CONF_VARS']['LANG'] ?? [],
                'RTE' => $GLOBALS['TYPO3_CONF_VARS']['RTE'] ?? [],
            ],
            'codeEditor' => json_decode(json_encode((new \ReflectionMethod(CodeEditor::class, 'buildConfiguration'))->invoke(GeneralUtility::makeInstance(CodeEditor::class))), true),
            'maxUploadFileSize' => GeneralUtility::getMaxUploadFileSize(),
        ];
    }
}
