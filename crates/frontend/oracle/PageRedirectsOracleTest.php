<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Frontend;

use TYPO3\CMS\Core\Cache\Backend\Typo3DatabaseBackend;
use TYPO3\CMS\Core\Database\ConnectionPool;

require_once __DIR__ . '/FrontendLoginOracleTest.php';
require_once __DIR__ . '/WebRequests.php';

/**
 * Records requests of pages of type "Link", "Shortcut" and mount points with all kinds of targets: where they
 * lead to, in which language, with which access rights, and what is no target.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/frontend/oracle/PageRedirectsOracleTest.php
 */
final class PageRedirectsOracleTest extends FrontendLoginOracleTest
{
    use WebRequests;

    protected const FIXTURE = 'page-redirects.json';

    protected const LANGUAGE_PRESETS = parent::LANGUAGE_PRESETS + [
        'FR' => ['id' => 2, 'title' => 'French', 'locale' => 'fr_FR.UTF8'],
    ];

    protected array $configurationToUseInTestInstance = [
        'SYS' => ['caching' => ['cacheConfigurations' => ['pages' => ['backend' => Typo3DatabaseBackend::class]]]],
    ];

    /** The pages of type "Link" by uid: name and link. */
    private const LINKS = [
        100 => ['address', 'https://external.example/path?a=b#top'],
        101 => ['address with more parts', 'https://external.example/ _blank css-class "A title" &x=1'],
        102 => ['mail address', 'mailto:mail@example.com'],
        103 => ['telephone number', 'tel:+49 123 456'],
        104 => ['file', 't3://file?uid=1'],
        105 => ['folder', 't3://folder?storage=1&identifier=/docs/'],
        106 => ['page', 't3://page?uid=2'],
        107 => ['page with parameters and fragment', 't3://page?uid=2&foo=bar#7'],
        108 => ['itself', 't3://page?uid=108'],
        109 => ['current page', 't3://page?uid=current'],
        110 => ['circle 1', 't3://page?uid=111'],
        111 => ['circle 2', 't3://page?uid=110'],
        112 => ['another link to a page', 't3://page?uid=106'],
        113 => ['page for members', 't3://page?uid=3'],
        114 => ['hidden page', 't3://page?uid=9'],
        115 => ['unknown page', 't3://page?uid=999'],
        116 => ['nothing', ''],
        117 => ['address without a scheme', '//evil.example/'],
        118 => ['JavaScript', 'javascript:alert(1)'],
        119 => ['address with a header', "https://external.example/\r\nSet-Cookie: a=b"],
        120 => ['record', 't3://record?identifier=news&uid=1'],
        121 => ['shortcut', 't3://page?uid=200'],
        122 => ['another link to an address', 't3://page?uid=100'],
        123 => ['its own address', 'http://website.local/p123'],
        124 => ['other target in German', 't3://page?uid=2'],
        125 => ['unknown file', 't3://file?uid=99'],
        126 => ['path of a file', 'fileadmin/readme.txt'],
        128 => ['host', 'external.example'],
        129 => ['page type', 't3://page?uid=2&type=98'],
        130 => ['parameters only', '?foo=bar'],
        131 => ['file of an extension', 'EXT:core/Resources/Public/Icons/Extension.svg'],
        132 => ['umlauts', 'https://exämple.example/pfäd?ä=ö'],
        133 => ['other scheme', 'ftp://external.example/file'],
        134 => ['page of another site', 't3://page?uid=151'],
        135 => ['uid of a page', '2'],
        136 => ['uid of a page with type and fragment', '2,98#7 - - - &foo=bar'],
        137 => ['folder page', 't3://page?uid=20'],
        138 => ['page of a mount point', 't3://page?uid=220'],
        139 => ['path of a missing file', 'fileadmin/missing.txt'],
        140 => ['unknown handler', 't3://other?uid=1'],
        141 => ['current page with parameters', 't3://page?uid=current&foo=bar#7'],
        142 => ['zero', '0'],
        143 => ['TypoScript in the link', 'https://external.example/{page:title}'],
        144 => ['quotes', 'https://external.example/"><script>'],
    ];

    /** The shortcuts by uid: name, mode and target. */
    private const SHORTCUTS = [
        200 => ['page', 0, 2],
        201 => ['first subpage', 1, 0],
        202 => ['parent', 3, 0],
        203 => ['itself', 0, 203],
        204 => ['circle 1', 0, 205],
        205 => ['circle 2', 0, 204],
        206 => ['unknown page', 0, 999],
        207 => ['hidden page', 0, 9],
        208 => ['page for members', 0, 3],
        209 => ['no target', 0, 0],
        210 => ['another shortcut', 0, 200],
        211 => ['link to an address', 0, 100],
        212 => ['link to a page', 0, 106],
        213 => ['page of another site', 0, 151],
        214 => ['other target in German', 0, 2],
        215 => ['first subpage without subpages', 1, 0],
        216 => ['folder', 0, 20],
        217 => ['first subpage of another page', 1, 201],
        218 => ['mount point', 0, 220],
    ];

    public static function scenarios(): \Generator
    {
        $languages = static fn(int $uid): array => [
            self::get_('/p' . $uid),
            self::get_('/de/p' . $uid),
            self::get_('/fr/p' . $uid),
        ];
        foreach (['link' => self::LINKS, 'shortcut' => self::SHORTCUTS] as $type => $pages) {
            foreach ($pages as $uid => [$name]) {
                yield $type . ': ' . $name => self::scenario([
                    ...$languages($uid),
                    self::get_('/p' . $uid . '?{cHash:id=' . $uid . '&foo=bar&bar[a]=%26}'),
                    self::get_('/?id=' . $uid),
                    self::get_('/p' . $uid . '?type=98'),
                    self::post(['a' => 'b'], [], '/p' . $uid),
                ]);
            }
        }
        yield 'mount point' => self::scenario([...$languages(220), self::get_('/p220?type=98'), self::get_('/p220?MP=2-220')], ['FE' => ['enable_mount_pids' => true]]);
        yield 'mount point of a shortcut and a link' => self::scenario([self::get_('/p218'), self::get_('/p138')], ['FE' => ['enable_mount_pids' => true]]);
        $links = ['page.90 = COA'];
        foreach ([1, 2, 3, 14, 13, 151, 200, 218, 220, 232, 233] as $index => $uid) {
            array_push($links, 'page.90.' . $index . ' = TEXT', 'page.90.' . $index . '.value = To ' . $uid, 'page.90.' . $index . '.wrap = [|]', 'page.90.' . $index . '.typolink.parameter = ' . $uid, 'page.90.' . $index . '.typolink.linkAccessRestrictedPages = 1');
        }
        $mounted = [self::get_('/p220'), self::get_('/p220/child'), self::get_('/public'), self::get_('/public/child'), self::get_('/p220/child/below'), self::get_('/de/p220/child'), self::get_('/')];
        foreach (['', 'MP_disableTypolinkClosestMPvalue = 1'] as $config) {
            yield 'links below a mount point ' . $config => self::scenario($mounted, ['FE' => ['enable_mount_pids' => true]], [], [...$links, ...($config !== '' ? ['config.' . $config] : [])]);
        }
        yield 'mount points switched off' => self::scenario([self::get_('/p220')], ['FE' => ['enable_mount_pids' => false]]);
        $some = [self::get_('/p100'), self::get_('/p106'), self::get_('/p107'), self::get_('/p104'), self::get_('/p200'), self::get_('/p102'), self::get_('/p116')];
        yield 'information about redirects' => self::scenario($some, ['FE' => ['exposeRedirectInformation' => true]]);
        yield 'access of members' => self::scenario([
            self::get_('/public'),
            self::get_('/p127'),
            self::get_('/p113'),
            self::get_('/p208'),
            self::login(),
            self::get_('/p127'),
            self::get_('/p113'),
            self::get_('/p208'),
        ]);
        yield 'administrator' => self::scenario([
            self::get_('/p114', ['backendUser' => 1]),
            self::get_('/p207'),
            self::get_('/p145'),
            self::get_('/p100?ADMCMD_simUser=1'),
            self::get_('/p106?ADMCMD_simUser=1'),
            self::get_('/p200?ADMCMD_simUser=1'),
        ]);
        yield 'files that are not public' => self::scenario([self::get_('/p104'), self::get_('/p126')], [], ['UPDATE sys_file_storage SET is_public = 0 WHERE uid = 1']);
        yield 'https' => self::scenario([self::get_('https://website.local/p104'), self::get_('https://website.local/p106'), self::get_('https://website.local/p200')], [], [], [], '/');
        foreach (['absRefPrefix = /', 'absRefPrefix = https://cdn.example/', 'forceAbsoluteUrls = 1', "linkVars = foo(int)", 'typolinkLinkAccessRestrictedPages = 41', 'typolinkLinkAccessRestrictedPages = NONE', 'no_cache = 1'] as $config) {
            yield 'configuration: ' . $config => self::scenario([...$some, self::get_('/p113'), self::get_('/p208'), self::get_('/p106?{cHash:id=106&foo=5}'), self::get_('/p100?{cHash:id=100&foo=5}')], [], [], ['config.' . $config]);
        }
        yield 'without a PAGE object' => self::scenario([self::get_('/p100'), self::get_('/p200')], [], [], ['page >']);
        yield 'cached target' => self::scenario([self::get_('/public'), self::get_('/p106', ['time' => 1]), self::get_('/p106', ['time' => 2]), self::get_('/public', ['time' => 3])]);
        yield 'error page for links without a target' => self::scenario(
            [self::get_('/p116'), self::get_('/p102'), self::get_('/p115'), self::get_('/p113'), self::get_('/p209')],
            [],
            [],
            [],
            'http://website.local/',
            [
                ['errorCode' => 404, 'errorHandler' => 'Page', 'errorContentSource' => 't3://page?uid=2'],
                ['errorCode' => 403, 'errorHandler' => 'Page', 'errorContentSource' => 't3://page?uid=106'],
            ]
        );
    }

    private static function scenario(array $steps, array $configuration = [], array $sql = [], array $typoScript = [], string $base = 'http://website.local/', array $handlers = []): array
    {
        $language = static fn(string $name, string $base, array $more = []): array => $more + [
            'languageId' => self::LANGUAGE_PRESETS[$name]['id'],
            'title' => self::LANGUAGE_PRESETS[$name]['title'],
            'navigationTitle' => '',
            'base' => $base,
            'locale' => self::LANGUAGE_PRESETS[$name]['locale'],
            'flag' => 'global',
        ];
        $languages = [
            $language('EN', '/'),
            $language('DE', '/de/', ['fallbackType' => 'fallback', 'fallbacks' => '0']),
            $language('FR', '/fr/', ['fallbackType' => 'strict', 'fallbacks' => '']),
        ];
        return [$steps, $configuration, $typoScript, $sql, [
            'oracle' => [['rootPageId' => 1, 'base' => $base], $languages, $handlers],
            'second' => [['rootPageId' => 150, 'base' => 'http://second.local/'], $languages],
        ]];
    }

    protected function importFixtures(): void
    {
        parent::importFixtures();
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('pages');
        $add = static function (int $uid, int $doktype, array $fields) use ($connection): void {
            $connection->insert('pages', $fields + [
                'uid' => $uid, 'pid' => 1, 'sorting' => $uid * 256, 'title' => 'Page ' . $uid, 'slug' => '/p' . $uid, 'doktype' => $doktype, 'fe_group' => '0',
            ]);
        };
        foreach (self::LINKS as $uid => [, $link]) {
            // A menu with a link nobody can resolve fails
            $add($uid, 3, ['link' => $link, 'nav_hide' => (int)($uid === 140)]);
        }
        $add(127, 3, ['link' => 'https://external.example/members', 'fe_group' => '1']);
        $add(145, 3, ['link' => 'https://external.example/hidden', 'hidden' => 1]);
        foreach (self::SHORTCUTS as $uid => [, $mode, $target]) {
            $add($uid, 4, ['shortcut_mode' => $mode, 'shortcut' => $target] + ($uid === 202 ? ['pid' => 2] : []));
        }
        $add(220, 7, ['mount_pid' => 2, 'mount_pid_ol' => 1]);
        $add(230, 1, ['pid' => 201, 'hidden' => 1]);
        $add(231, 254, ['pid' => 201]);
        $add(232, 1, ['pid' => 201]);
        $add(233, 1, ['pid' => 14, 'slug' => '/public/child/below']);
        $translation = static fn(int $parent, int $language, array $fields): array => $fields + ['sys_language_uid' => $language, 'l10n_parent' => $parent, 'slug' => '/p' . $parent];
        $add(300, 3, $translation(124, 1, ['link' => 'https://external.example/deutsch']));
        $add(301, 3, $translation(100, 2, ['link' => 'https://external.example/french']));
        $add(302, 3, $translation(106, 2, ['link' => 't3://page?uid=2']));
        $add(303, 4, $translation(214, 1, ['shortcut' => 14]));
        $add(304, 4, $translation(200, 2, ['shortcut' => 2]));
        $add(305, 1, $translation(2, 2, ['slug' => '/publique']));
        $add(150, 1, ['pid' => 0, 'is_siteroot' => 1, 'slug' => '/']);
        $add(151, 1, ['pid' => 150]);
        $connection->insert('sys_template', ['uid' => 150, 'pid' => 150, 'root' => 1, 'clear' => 3, 'title' => 'Second', 'config' => "@import 'EXT:rust_oracle_login/Configuration/TypoScript/setup.typoscript'"]);
    }
}
