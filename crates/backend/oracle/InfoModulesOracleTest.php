<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

use TYPO3\CMS\Core\Database\ConnectionPool;

require_once __DIR__ . '/BackendModulesOracleTest.php';

/**
 * Records the status modules of EXT:info (`web_info_overview`, `web_info_translations`), the
 * preview of EXT:viewpage (`page_preview`), "About TYPO3 CMS" (`about`) and the overview pages of
 * modules with sub modules.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/InfoModulesOracleTest.php
 */
final class InfoModulesOracleTest extends BackendModulesOracleTest
{
    protected const FIXTURE = 'info-modules.json';

    protected array $coreExtensionsToLoad = ['fluid_styled_content', 'info', 'viewpage', 'belog', 'beuser', 'reports', 'linkvalidator', 'lowlevel'];

    protected array $testExtensionsToLoad = ['crates/backend/oracle/Extensions/rust_oracle_sudo_mode'];

    private const HOST_SITE = 'https://www.example.com:8443/base/';

    protected function setUp(): void
    {
        parent::setUp();
        $this->writeSiteConfiguration(
            'host',
            $this->buildSiteConfiguration(40, self::HOST_SITE),
            [
                $this->buildDefaultLanguageConfiguration('EN', self::HOST_SITE),
                $this->buildLanguageConfiguration('DE', self::HOST_SITE . 'de/', ['EN']),
            ],
        );
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('pages');
        $connection->executeStatement("UPDATE be_groups SET groupMods = groupMods || ',content_status,web_info_overview,web_info_translations,page_preview,about'");
        $access = ['perms_userid' => 1, 'perms_groupid' => 1, 'perms_user' => 31, 'perms_group' => 27];
        foreach ([
            ['uid' => 40, 'pid' => 0, 'title' => 'Site with a host', 'slug' => '/', 'is_siteroot' => 1],
            ['uid' => 41, 'pid' => 40, 'title' => 'Mit Host', 'slug' => '/', 'sys_language_uid' => 1, 'l10n_parent' => 40],
            ['uid' => 42, 'pid' => 0, 'title' => 'Without site', 'slug' => '/without-site'],
            // names with markup, configuration of the translations
            ['uid' => 43, 'pid' => 2, 'title' => '<b>"Quoted" & more</b>', 'nav_title' => 'Nav <i>title</i>', 'slug' => '/two-columns/quoted', 'sorting' => 512, 'l18n_cfg' => 1, 'backend_layout' => 'missing', 'php_tree_stop' => 1, 'lastUpdated' => 1700000000],
            ['uid' => 44, 'pid' => 43, 'title' => 'Below a stop', 'slug' => '/two-columns/quoted/below', 'l18n_cfg' => 2, 'TSconfig' => 'a = b'],
            ['uid' => 45, 'pid' => 14, 'title' => 'Third level', 'slug' => '/two-columns/inherited/third', 'l18n_cfg' => 3, 'hidden' => 1],
            ['uid' => 46, 'pid' => 2, 'title' => 'Ausgeblendet', 'nav_title' => 'Nav <i>', 'slug' => '/ausgeblendet', 'sys_language_uid' => 1, 'l10n_parent' => 43, 'hidden' => 1],
            // two translations of one page
            ['uid' => 47, 'pid' => 2, 'title' => 'Doppelt', 'slug' => '/doppelt', 'sys_language_uid' => 1, 'l10n_parent' => 14],
            ['uid' => 48, 'pid' => 2, 'title' => 'Doppelt 2', 'slug' => '/doppelt-2', 'sys_language_uid' => 1, 'l10n_parent' => 14],
        ] as $page) {
            $connection->insert('pages', $page + $access + ['doktype' => 1]);
        }
        // the editor may see but not edit this page, and not see this one
        $connection->update('pages', ['perms_groupid' => 0], ['uid' => 18]);
        $connection->update('pages', ['l18n_cfg' => 1], ['uid' => 9]);
    }

    protected function environment(): array
    {
        $environment = parent::environment();
        $environment['sites']['host'] = file_get_contents($this->instancePath . '/typo3conf/sites/host/config.yaml');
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
        $module = static fn(string $path, string $query = '', array $body = []): array => [
            $body === [] ? 'GET' : 'POST',
            $https . '/typo3/module' . $path . '?token={token:/typo3/module' . $path . '}' . ($query !== '' ? '&' . $query : ''),
            ['headers' => ['Referer' => $https . '/typo3/main']] + ($body !== [] ? ['body' => $body] : []),
        ];
        $with = static fn(array $step, array $options): array => [$step[0], $step[1], $options + $step[2]];
        $overview = static fn(string $query = '', array $body = []): array => $module('/web/info/overview', $query, $body);
        $translations = static fn(string $query = '', array $body = []): array => $module('/web/info/translations', $query, $body);
        $preview = static fn(string $query = '', array $body = []): array => $module('/page-preview', $query, $body);
        $open = $module('/content/status', 'id=1');

        foreach (['admin', 'editor'] as $user) {
            yield $user . ' overview' => [[
                ...$start($user),
                $open,
                $overview('id=1'),
                $overview('id=1&depth=1'),
                $overview('id=1&depth=999&pages=1'),
                $overview('id=2', ['depth' => '2', 'pages' => '3']),
                $overview('id=2&pages=2'),
                // the settings of the last requests
                $overview('id=4'),
                $overview('id=4&lang=1&depth=1'),
                $overview('id=1&lang=1&depth=2&pages=0'),
                $overview('id=43'),
                $overview('id=1&depth=7&pages=9&lang=5'),
                $overview('id=7&pages=0'),
                $overview('id=9'),
                $overview('id=6&pages=3'),
                $overview('id=13'),
                $overview('id=0'),
                $overview(),
                $overview('id=18'),
                $overview('id=999'),
                $overview('id=text'),
                // the module opens again
                $module('/content/status', 'id=2'),
                $module('/content/status'),
            ]];
            yield $user . ' translations' => [[
                ...$start($user),
                $open,
                $translations('id=1'),
                $translations('id=1&depth=1'),
                $translations('id=1&depth=999&lang=1'),
                $translations('id=2', ['depth' => '3', 'lang' => '0']),
                $translations('id=2&lang=2'),
                $translations('id=4'),
                $translations('id=43&lang=0'),
                $translations('id=1&depth=8&lang=9'),
                $translations('id=9'),
                $translations('id=42'),
                $translations('id=0'),
                $translations(),
                $translations('id=18'),
                $translations('id=999'),
            ]];
            yield $user . ' preview' => [[
                ...$start($user),
                $preview('id=1'),
                $preview('id=4&languages%5B0%5D=1'),
                $preview('id=2'),
                $preview('id=2&languages%5B0%5D=2'),
                $preview('id=4&languages%5B0%5D=7'),
                $preview('id=6'),
                $preview('id=7'),
                $preview('id=13'),
                $preview('id=9'),
                $preview('id=43'),
                $preview('id=0'),
                $preview(),
                $preview('id=18'),
                $preview('id=999'),
                $with($preview('id=1'), ['headers' => ['Referer' => $https . '/typo3/main', 'Sec-Fetch-Dest' => 'document']]),
            ]];
        }
        yield 'admin sites' => [[
            ...$start('admin'),
            $open,
            $preview('id=40'),
            $preview('id=40&languages%5B0%5D=1'),
            $preview('id=42'),
            $overview('id=40&depth=1'),
            $overview('id=42'),
            $translations('id=40&depth=1'),
        ]];
        $fields = 'page.mod.web_info.fieldDefinitions {
              0.fields = title, uid,unknown_field , doktype,table_unknown,table_tt_content,php_tree_stop,TSconfig
              4.label =
              4.fields = uid,title,nav_title,categories,shortcut,backend_layout
              5.label = Own <b>label</b>
              5.fields = slug
            }
            page.mod.web_view.type = 98
            page.mod.web_view.previewFrameWidths {
              1024.label = Own & <b>width</b>
              1024.type = desktop
              wide.width = 50%
              wide.height = 500
              small.label = LLL:EXT:viewpage/Resources/Private/Language/locallang.xlf:custom
              small.type = watch
              small.width = 200
            }
            options.pageTree.showPageIdWithTitle = 1';
        foreach (['admin', 'editor'] as $user) {
            yield $user . ' TSconfig' => [[
                ...$start($user),
                $open,
                $overview('id=2&depth=1'),
                $overview('id=2&pages=4'),
                $overview('id=2&pages=5'),
                $translations('id=2&depth=1'),
                $preview('id=2'),
                $preview('id=13'),
            ], [$user => $fields]];
        }
        yield 'editor without the right to change pages' => [[
            ...$start('editor'),
            $with($overview('id=2&depth=1'), ['sql' => ["UPDATE be_groups SET tables_modify = 'tt_content'"]]),
            $overview('id=2&pages=1'),
            $translations('id=2&depth=1'),
            // the titles link to the Page module only with access to it
            $with($translations('id=2&depth=1'), ['sql' => ["UPDATE be_groups SET groupMods = replace(groupMods, 'web_layout', '')"]]),
        ]];
        yield 'editor without selector' => [[
            ...$start('editor'),
            $preview('id=4&languages%5B0%5D=1'),
        ], ['editor' => 'page.mod.SHARED.view.disableLanguageSelector = 1']];
        yield 'preview data' => [[
            ...$start('admin'),
            // the size the JavaScript stores
            ['POST', $https . '/typo3/ajax/usersettings/process?token={token:/typo3/ajax/usersettings/process}', ['compare' => false, 'body' => [
                'action' => 'set',
                'key' => 'moduleData.page_preview.States',
                'value' => ['current' => ['label' => 'My <b>size</b>', 'width' => '100', 'height' => '900'], 'custom' => ['width' => '640', 'height' => 'x']],
            ]]],
            $preview('id=1'),
        ]];
        yield 'admin overviews' => [[
            ...$start('admin'),
            $open,
            $module('/content/status', 'id=0'),
            $module('/content/status', 'id=43'),
            $module('/content/status', '', ['id' => '2']),
            $module('/link-management'),
            $module('/integrations'),
            $module('/system/reports'),
            $module('/help/about'),
        ]];
        $statistics = $module('/system/reports/statistics');
        $content = static fn(string $query = ''): array => $module('/system/reports/content-statistics', $query);
        yield 'reports' => [[
            ...$start('admin'),
            $module('/system/reports'),
            $statistics,
            $content(),
            // deleted, lost and unknown records
            $with($statistics, ['sql' => [
                "INSERT INTO tt_content (uid, pid, CType, header, tstamp) VALUES (900, 9999, 'text', '<b>\"Lost\"</b> & <i>a rather long header</i>', 1700000000)",
                "INSERT INTO pages (uid, pid, title, doktype, slug) VALUES (901, 9998, 'Lost page <script>', 1, '/lost')",
                "INSERT INTO tt_content (uid, pid, CType, header, tstamp) VALUES (902, 901, 'text', 'On a lost page', 1700000000)",
                "INSERT INTO tt_content (uid, pid, CType, header, tstamp, hidden) VALUES (903, 1, 'uploads', 'Hidden <b>only</b>', 1700000000, 1)",
                "INSERT INTO tt_content (uid, pid, CType, header, tstamp, deleted) VALUES (904, 1, 'table', 'Deleted only', 1700000000, 1)",
                'UPDATE pages SET deleted = 1 WHERE uid = 45',
                'UPDATE pages SET doktype = 77 WHERE uid = 44',
            ]]),
            $content(),
            $content('ctype=text'),
            $content('ctype=text&page=2'),
            $content('ctype=text&page=3'),
            $content('ctype=text&page=99'),
            $content('ctype=text&page=0'),
            $content('ctype=text&page=x'),
            $content('ctype=uploads'),
            $content('ctype=table'),
            $content('ctype=menu_sitemap'),
            $content('ctype=unknown_type'),
            $content('ctype=nowhere'),
            $content('ctype%5B%5D=text'),
            // the notice on the severity of the last status report
            $with($module('/help/about'), ['sql' => [
                "DELETE FROM sys_registry WHERE entry_namespace = 'tx_reports'",
                "INSERT INTO sys_registry (uid, entry_namespace, entry_key, entry_value) VALUES (500, 'tx_reports', 'status.highestSeverity', 'i:1;')",
            ]]),
            $with($module('/help/about'), ['sql' => ["UPDATE sys_registry SET entry_value = 'i:0;' WHERE entry_namespace = 'tx_reports'"]]),
            $with($module('/system/reports/status'), ['ported' => false]),
        ]];
        yield 'editor reports' => [[
            ...$start('editor'),
            $module('/system/reports'),
            $statistics,
            $content('ctype=text'),
            $module('/system/reports/status'),
            $with($module('/help/about'), ['sql' => ["INSERT INTO sys_registry (uid, entry_namespace, entry_key, entry_value) VALUES (500, 'tx_reports', 'status.highestSeverity', 'i:2;')"]]),
        ]];
        yield 'editor overviews' => [[
            ...$start('editor'),
            $open,
            $module('/help/about'),
            $with($module('/content/status', 'id=1'), ['sql' => ["UPDATE be_groups SET groupMods = 'web_layout,content_status,web_info_translations'"]]),
            $with($module('/content/status', 'id=1'), ['sql' => ["UPDATE be_groups SET groupMods = 'web_layout,content_status'"]]),
            $with($module('/content/status', 'id=1'), ['sql' => ["UPDATE be_groups SET groupMods = 'web_layout'"]]),
            $overview('id=1'),
            $translations('id=1'),
            $preview('id=1'),
            $module('/help/about'),
        ]];
    }
}
