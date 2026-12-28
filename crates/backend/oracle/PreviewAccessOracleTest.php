<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

use TYPO3\CMS\Core\Cache\Backend\Typo3DatabaseBackend;
use TYPO3\CMS\Core\Database\ConnectionPool;

require_once __DIR__ . '/BackendModulesOracleTest.php';

/**
 * Records the links of the backend to pages with frontend groups and times, and what an editor sees behind them: the
 * list and page module, the page tree, the live search, the info module, the preview, the context menu and the element
 * information, and the pages with a simulated group and time.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/PreviewAccessOracleTest.php
 */
final class PreviewAccessOracleTest extends BackendModulesOracleTest
{
    protected const FIXTURE = 'preview-access.json';

    protected array $coreExtensionsToLoad = ['info', 'viewpage'];

    /** The page cache has to outlive a request: a preview must not end there, or come from there. */
    protected array $configurationToUseInTestInstance = [
        'SYS' => [
            'sitename' => 'Rust Previews',
            'caching' => ['cacheConfigurations' => ['pages' => ['backend' => Typo3DatabaseBackend::class]]],
        ],
    ];

    private const SITE = 'https://localhost/preview/';

    private const FUTURE = 1900000025;
    private const PAST = 1600000000;

    /** What is special about a page; without `slug` it is below the page of its `pid`. */
    private const PAGES = [
        60 => ['title' => 'Preview', 'slug' => '/', 'is_siteroot' => 1, 'pid' => 0],
        61 => ['title' => 'Hide at login', 'fe_group' => '-1'],
        62 => ['title' => 'Any login', 'fe_group' => '-2'],
        63 => ['title' => 'One group', 'fe_group' => '5'],
        64 => ['title' => 'Two groups', 'fe_group' => '5,6'],
        65 => ['title' => 'Group for subpages', 'fe_group' => '6', 'extendToSubpages' => 1],
        66 => ['title' => 'Below a group', 'pid' => 65],
        67 => ['title' => 'Own group below a group', 'pid' => 65, 'fe_group' => '5'],
        68 => ['title' => 'Any login for subpages', 'fe_group' => '-2', 'extendToSubpages' => 1],
        69 => ['title' => 'Below any login', 'pid' => 68],
        70 => ['title' => 'In the future', 'starttime' => self::FUTURE],
        71 => ['title' => 'In the past', 'endtime' => self::PAST],
        72 => ['title' => 'Group in the future', 'starttime' => self::FUTURE, 'fe_group' => '5'],
        73 => ['title' => 'Any login and a group', 'fe_group' => '-2,5'],
        74 => ['title' => 'A group and any login', 'fe_group' => '5,-2'],
        75 => ['title' => 'Hide at login and a group', 'fe_group' => '-1,5'],
        76 => ['title' => 'Hidden group', 'hidden' => 1, 'fe_group' => '5'],
        77 => ['title' => 'Unknown group', 'fe_group' => '99'],
        78 => ['title' => 'Jede Anmeldung', 'fe_group' => '-2', 'sys_language_uid' => 1, 'l10n_parent' => 62],
        79 => ['title' => 'Hidden with translation', 'hidden' => 1],
        80 => ['title' => 'Versteckt mit Sprache', 'sys_language_uid' => 1, 'l10n_parent' => 79],
        81 => ['title' => 'Any login in the past', 'endtime' => self::PAST, 'fe_group' => '-2'],
        82 => ['title' => 'With hidden translation'],
        83 => ['title' => 'Versteckte Fassung', 'hidden' => 1, 'sys_language_uid' => 1, 'l10n_parent' => 82],
    ];

    protected function setUp(): void
    {
        parent::setUp();
        $this->writeSiteConfiguration('preview', $this->buildSiteConfiguration(60, self::SITE), [
            $this->buildDefaultLanguageConfiguration('EN', self::SITE),
            $this->buildLanguageConfiguration('DE', self::SITE . 'de/', ['EN']),
        ]);
        $pool = $this->get(ConnectionPool::class);
        $access = ['perms_userid' => 1, 'perms_groupid' => 1, 'perms_user' => 31, 'perms_group' => 27, 'doktype' => 1, 'pid' => 60];
        foreach (self::PAGES as $uid => $page) {
            $slug = '/' . trim((string)preg_replace('/[^a-z]+/', '-', strtolower($page['title'])), '-');
            $pool->getConnectionForTable('pages')->insert('pages', $page + $access + ['uid' => $uid, 'slug' => $slug, 'sorting' => $uid * 16]);
            $pool->getConnectionForTable('tt_content')->insert('tt_content', ['pid' => 60, 'uid' => 600 + $uid, 'header' => 'Content ' . $uid, 'CType' => 'text', 'colPos' => 0, 'sorting' => $uid * 16] + array_intersect_key($page, ['fe_group' => 1, 'starttime' => 1, 'endtime' => 1]));
        }
        foreach ([3 => ['deleted' => 1], 4 => ['hidden' => 1], 5 => [], 6 => []] as $uid => $group) {
            if ($this->dataName() !== 'without groups' || $group !== []) {
                $pool->getConnectionForTable('fe_groups')->insert('fe_groups', $group + ['uid' => $uid, 'pid' => 6, 'title' => 'Group ' . $uid]);
            }
        }
        $pool->getConnectionForTable('sys_template')->insert('sys_template', ['uid' => 60, 'pid' => 60, 'title' => 'Preview', 'root' => 1, 'clear' => 3, 'config' => "
            page = PAGE
            page.10 = TEXT
            page.10.field = title
            page.20 = HMENU
            page.20.special = directory
            page.20.special.value = 60
            page.20.1 = TMENU
            page.20.1.NO.wrapItemAndSub = <li>|</li>
            page.30 = CONTENT
            page.30.table = tt_content
            page.30.select.pidInList = 60
            page.30.renderObj = TEXT
            page.30.renderObj.field = header
            page.30.renderObj.wrap = <p>|</p>
            page.40 = TEXT
            page.40.data = date : Y-m-d H:i
            page.40.wrap = <p>|</p>
            [frontend.user.isLoggedIn]
            page.50 = TEXT
            page.50.value = logged in
            [END]
            [5 in frontend.user.userGroupIds]
            page.60 = TEXT
            page.60.value = group five
            [END]
            [date('Y') > 2028]
            page.70 = TEXT
            page.70.value = simulated year
            [END]
        "]);
        $groups = $pool->getConnectionForTable('be_groups');
        $groups->executeStatement(\TYPO3\CMS\RustOracle\Schema\SqlOfTheSystem::statement("UPDATE be_groups SET db_mountpoints = db_mountpoints || ',60', groupMods = groupMods || ',content_status,web_info_overview,page_preview'"));
        if (str_contains($this->dataName(), 'German')) {
            $pool->getConnectionForTable('be_users')->update('be_users', ['lang' => 'de'], ['username' => 'admin']);
        }
    }

    protected function environment(): array
    {
        $environment = parent::environment();
        $environment['sites']['preview'] = file_get_contents($this->instancePath . '/typo3conf/sites/preview/config.yaml');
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
        $backend = static fn(string $path, string $query): array => [
            'GET',
            $https . '/typo3' . $path . '?token={token:/typo3' . $path . '}&' . $query,
            ['headers' => ['Referer' => $https . '/typo3/main']],
        ];
        $requests = [];
        foreach (array_keys(self::PAGES) as $page) {
            $requests[] = $backend('/module/content/records', 'id=' . $page);
        }
        foreach ([60, 61, 62, 64, 66, 67, 69, 70, 73, 77, 81] as $page) {
            $requests[] = $backend('/module/web/layout', 'id=' . $page);
            $requests[] = $backend('/module/page-preview', 'id=' . $page);
            $requests[] = $backend('/module/web/info/overview', 'id=' . $page . '&depth=1');
            $requests[] = $backend('/ajax/context-menu', 'table=pages&uid=' . $page);
            $requests[] = $backend('/record/info', 'table=pages&uid=' . $page);
        }
        $requests[] = $backend('/module/page-preview', 'id=62&languages%5B0%5D=1');
        // Translations of pages are pages of their own here
        $requests[] = $backend('/record/new', 'id=78');
        $requests[] = $backend('/ajax/context-menu', 'table=pages&uid=78');
        $requests[] = $backend('/record/info', 'table=pages&uid=78');
        $requests[] = $backend('/ajax/page/tree/fetchData', 'depth=99');
        $requests[] = $backend('/ajax/page/tree/filterData', 'q=login');
        foreach (['login', 'group', 'Content'] as $term) {
            $requests[] = $backend('/ajax/livesearch/search', http_build_query(['query' => $term, 'searchProviders' => ['TYPO3\\CMS\\Backend\\Search\\LiveSearch\\PageRecordProvider', 'TYPO3\\CMS\\Backend\\Search\\LiveSearch\\DatabaseRecordProvider']]));
        }
        foreach (['admin', 'editor'] as $user) {
            yield $user => [[...$start($user), ...$requests]];
        }
        yield 'menu without site settings' => [[...$start('admin'), $backend('/ajax/context-menu', 'table=pages&uid=60'), $backend('/ajax/context-menu', 'table=pages&uid=60&context=tree')], ['admin' => "options.contextMenu.table.pages.disableItems = editSiteSettings\noptions.contextMenu.table.pages.tree.disableItems = edit"]];
        yield 'without groups' => [[...$start('admin'), $backend('/module/content/records', 'id=62'), $backend('/module/content/records', 'id=64'), $backend('/module/content/records', 'id=69')]];

        $visit = static fn(string $path): array => ['GET', self::SITE . $path];
        $pages = [
            '', 'hide-at-login', 'hide-at-login?ADMCMD_simUser=-1', 'any-login', 'any-login?ADMCMD_simUser=5', 'any-login?ADMCMD_simUser=-2', 'any-login?ADMCMD_simUser=6',
            'one-group', 'one-group?ADMCMD_simUser=5', 'one-group?ADMCMD_simUser=6', 'one-group?ADMCMD_simUser=999', 'two-groups?ADMCMD_simUser=5,6', 'two-groups?ADMCMD_simUser=6', 'two-groups?ADMCMD_simUser=5,5,,0,6',
            'below-a-group', 'below-a-group?ADMCMD_simUser=6', 'own-group-below-a-group?ADMCMD_simUser=6', 'own-group-below-a-group?ADMCMD_simUser=5,6', 'below-any-login?ADMCMD_simUser=5',
            'in-the-future', 'in-the-future?ADMCMD_simTime=1900000080', 'in-the-future?ADMCMD_simTime=1900000025', 'in-the-past?ADMCMD_simTime=1599999999', 'in-the-past',
            'group-in-the-future?ADMCMD_simTime=1900000080&ADMCMD_simUser=5', 'group-in-the-future?ADMCMD_simTime=1900000080', 'any-login-in-the-past?ADMCMD_simTime=1599999999&ADMCMD_simUser=5',
            'any-login-and-a-group?ADMCMD_simUser=5', 'a-group-and-any-login?ADMCMD_simUser=5,-2', 'hidden-group?ADMCMD_simUser=5', 'unknown-group?ADMCMD_simUser=99',
            'de/jede-anmeldung?ADMCMD_simUser=5', 'de/versteckt-mit-sprache', 'hidden-with-translation', 'de/versteckte-fassung', 'with-hidden-translation',
            '?ADMCMD_simUser=0', '?ADMCMD_simUser=', '?ADMCMD_simUser=x', '?ADMCMD_simUser[]=5', '?ADMCMD_simTime=0', '?ADMCMD_simTime=x', '?ADMCMD_simTime=-5', '?ADMCMD_simTime[]=1',
            // First with a group that is none, then without: what is in the cache
            'group-for-subpages', 'hide-at-login-and-a-group?ADMCMD_simUser=x', 'hide-at-login-and-a-group',
            // Nothing of a preview may stay for the next request
            '', 'any-login', 'in-the-future',
        ];
        foreach (['admin', 'editor'] as $user) {
            yield $user . ' visits' => [[...$start($user), ...array_map($visit, $pages)]];
        }
        yield 'admin visits in German' => [[...$start('admin'), $visit('any-login?ADMCMD_simUser=5'), $visit('in-the-future?ADMCMD_simTime=1900000080')]];
        // Without a login in the backend nothing is simulated
        yield 'visitor' => [array_map($visit, $pages)];
    }

    public static function tearDownAfterClass(): void
    {
        parent::tearDownAfterClass();
        $scenarios = json_decode((string)file_get_contents(__DIR__ . '/../tests/fixtures/' . self::FIXTURE))->scenarios;
        $body = static function (string $scenario, string $url) use ($scenarios): string {
            foreach ($scenarios->{$scenario}->steps as $step) {
                if (str_contains($step->request->url, $url)) {
                    return $step->response->status . ' ' . $step->response->body;
                }
            }
            throw new \RuntimeException('No request for ' . $url, 1766900001);
        };
        foreach ([
            'a link that simulates a group' => str_contains($body('editor', 'records?token'), 'preview') && str_contains($body('editor', '&id=62'), 'any-login?ADMCMD_simUser=5'),
            'no group to simulate' => !str_contains($body('without groups', '&id=62'), 'ADMCMD_simUser'),
            'links in the live search' => str_contains($body('editor', 'query=login'), 'Any login'),
            'a page for any login' => str_contains($body('editor visits', 'any-login?ADMCMD_simUser=5'), 'group five') && str_starts_with($body('visitor', 'any-login?ADMCMD_simUser=5'), '403'),
            'a hidden translation' => str_starts_with($body('admin visits', 'de/versteckte-fassung'), '200') && str_contains($body('admin visits', 'de/versteckte-fassung'), 'Versteckte Fassung'),
            'a page in the future' => str_contains($body('admin visits', 'in-the-future?ADMCMD_simTime=1900000080'), 'Content 70') && str_starts_with($body('visitor', 'in-the-future?ADMCMD_simTime=1900000080'), '404'),
        ] as $what => $isShown) {
            if (!$isShown) {
                throw new \RuntimeException('The recording does not show: ' . $what, 1766900002);
            }
        }
    }
}
