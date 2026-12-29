<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Frontend;

use TYPO3\CMS\Core\Cache\Backend\Typo3DatabaseBackend;
use TYPO3\CMS\Core\Database\ConnectionPool;

require_once __DIR__ . '/FrontendLoginOracleTest.php';
require_once __DIR__ . '/WebRequests.php';

/**
 * Records links on pages that are reached through mount points: inside of the mounted branch, out of it, to the mount
 * points and to pages of another site.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/frontend/oracle/MountPointLinksOracleTest.php
 */
final class MountPointLinksOracleTest extends FrontendLoginOracleTest
{
    use WebRequests;

    protected const FIXTURE = 'mount-point-links.json';

    protected array $testExtensionsToLoad = [
        'crates/frontend/oracle/Extensions/rust_oracle_login',
    ];

    protected array $configurationToUseInTestInstance = [
        'SYS' => ['caching' => ['cacheConfigurations' => ['pages' => ['backend' => Typo3DatabaseBackend::class]]]],
        'FE' => ['enable_mount_pids' => true],
    ];

    /** Doktype, parent, slug and more of a page. */
    private const PAGES = [
        // The branch that is mounted, with a branch below it that is mounted once more
        320 => [1, 1, '/branch', []],
        321 => [1, 320, '/branch/first', []],
        322 => [1, 321, '/branch/first/deep', []],
        323 => [1, 320, '/branch/second', []],
        330 => [1, 1, '/other', []],
        331 => [1, 330, '/other/page', []],
        324 => [7, 320, '/branch/nested', ['mount_pid' => 330, 'mount_pid_ol' => 0]],
        // With the content of the mounted page, and with its own
        340 => [7, 1, '/overlay', ['mount_pid' => 320, 'mount_pid_ol' => 1]],
        341 => [7, 1, '/own', ['mount_pid' => 320, 'mount_pid_ol' => 0]],
        342 => [1, 1, '/section', []],
        343 => [7, 342, '/section/overlay', ['mount_pid' => 320, 'mount_pid_ol' => 1]],
        344 => [1, 342, '/section/sibling', []],
        345 => [4, 1, '/shortcut-branch', ['shortcut' => 321]],
        // Another site, and a mount point of it in the first one
        350 => [1, 0, '/', ['is_siteroot' => 1]],
        351 => [1, 350, '/there', []],
        352 => [1, 351, '/there/below', []],
        353 => [7, 1, '/foreign', ['mount_pid' => 351, 'mount_pid_ol' => 1]],
    ];

    public static function scenarios(): \Generator
    {
        $links = ['page >', 'page = PAGE', 'page.10 = COA'];
        foreach ([1, 2, ...array_keys(self::PAGES)] as $index => $uid) {
            array_push($links, 'page.10.' . $index . ' = TEXT', 'page.10.' . $index . '.value = To ' . $uid, 'page.10.' . $index . '.wrap = [|]', 'page.10.' . $index . '.typolink.parameter = ' . $uid);
        }
        $menu = ['page >', 'page = PAGE', 'page.10 = HMENU', 'page.10.1 = TMENU', 'page.10.1.expAll = 1', 'page.10.1.NO.wrapItemAndSub = <li>|</li>', 'page.10.1.ACT = 1', 'page.10.1.ACT.wrapItemAndSub = <li class="act">|</li>', 'page.10.2 < page.10.1', 'page.10.3 < page.10.1'];
        $steps = array_map(static fn(string $path): array => self::get_($path), [
            '/', '/branch', '/branch/first', '/overlay', '/overlay/first', '/overlay/first/deep', '/overlay/second', '/own', '/own/first', '/section/overlay', '/section/overlay/first/deep', '/section/sibling',
            '/branch/nested', '/branch/nested/page', '/overlay/nested/page', '/foreign', '/foreign/below', '/overlay/first?MP=320-340', '/branch/first?MP=320-340', '/branch/first?MP=320-341', '/branch/first?MP=99-98', '/de/overlay/first',
        ]);
        $steps[] = ['GET', 'http://second.local/there'];
        yield 'links' => self::scenario($steps, $links);
        yield 'links without the closest mount point' => self::scenario($steps, [...$links, 'config.MP_disableTypolinkClosestMPvalue = 1']);
        yield 'menu' => self::scenario($steps, $menu);
        yield 'links with mount points switched off' => self::scenario($steps, $links, ['FE' => ['enable_mount_pids' => false]]);
    }

    private static function scenario(array $steps, array $typoScript, array $configuration = []): array
    {
        $languages = [
            ['languageId' => 0, 'title' => 'English', 'base' => '/', 'locale' => 'en_US.UTF-8'],
            ['languageId' => 1, 'title' => 'German', 'base' => '/de/', 'locale' => 'de_DE.UTF-8', 'fallbackType' => 'fallback', 'fallbacks' => '0'],
        ];
        return [$steps, $configuration, $typoScript, [], [
            'oracle' => [['rootPageId' => 1, 'base' => 'http://website.local/'], $languages],
            'second' => [['rootPageId' => 350, 'base' => 'http://second.local/'], $languages],
        ]];
    }

    protected function importFixtures(): void
    {
        parent::importFixtures();
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('pages');
        foreach (self::PAGES as $uid => [$doktype, $pid, $slug, $fields]) {
            $connection->insert('pages', $fields + ['uid' => $uid, 'pid' => $pid, 'sorting' => $uid * 256, 'title' => 'Page ' . $uid, 'slug' => $slug, 'doktype' => $doktype, 'fe_group' => '0']);
        }
        $connection->insert('sys_template', ['uid' => 350, 'pid' => 350, 'root' => 1, 'clear' => 3, 'title' => 'Second', 'config' => "page = PAGE\npage.10 = TEXT\npage.10.value = second"]);
    }
}
