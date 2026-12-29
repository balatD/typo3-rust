<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Frontend;

use TYPO3\CMS\Core\Cache\Backend\Typo3DatabaseBackend;
use TYPO3\CMS\Core\Crypto\HashAlgo;
use TYPO3\CMS\Core\Crypto\HashService;
use TYPO3\CMS\Core\Database\ConnectionPool;

require_once __DIR__ . '/FrontendLoginOracleTest.php';
require_once __DIR__ . '/WebRequests.php';

/**
 * Records what must not get out: private files of extensions by detours, files of a storage that is not public,
 * pages that exist but are not accessible, answers of other servers as error pages, and parameters in redirects.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/frontend/oracle/ProtectionOracleTest.php
 */
final class ProtectionOracleTest extends FrontendLoginOracleTest
{
    use WebRequests;

    protected const FIXTURE = 'protection.json';

    private const MTIME = 1733300000;
    private const EXTENSION = 'EXT:rust_oracle_files/Resources/';

    protected array $testExtensionsToLoad = [
        'crates/frontend/oracle/Extensions/rust_oracle_login',
        'crates/frontend/oracle/Extensions/rust_oracle_files',
    ];

    protected array $configurationToUseInTestInstance = [
        'SYS' => ['caching' => ['cacheConfigurations' => ['pages' => ['backend' => Typo3DatabaseBackend::class]]]],
    ];

    private const PATHS = [
        'public file' => self::EXTENSION . 'Public/Images/logo.svg',
        'private file' => self::EXTENSION . 'Private/secret.svg',
        'private file by a detour' => self::EXTENSION . 'Public/../Private/secret.svg',
        'private file by a longer detour' => self::EXTENSION . 'Public/Images/../../Private/./secret.svg',
        'encoded detour' => self::EXTENSION . 'Public/%2e%2e/Private/secret.svg',
        'encoded slashes' => self::EXTENSION . 'Public/..%2fPrivate%2fsecret.svg',
        'backslashes' => self::EXTENSION . 'Public\\..\\Private\\secret.svg',
        'encoded name of the folder' => self::EXTENSION . '%50rivate/secret.svg',
        'double slashes' => self::EXTENSION . '/Private//secret.svg',
        'double slash behind the extension' => 'EXT:rust_oracle_files//Resources/Private/secret.svg',
        'dots' => self::EXTENSION . './Private/secret.svg',
        'private file with a query' => self::EXTENSION . 'Private/secret.svg?x=1',
        'private file with a fragment' => self::EXTENSION . 'Private/secret.svg#x',
        'other case of the extension' => 'EXT:Rust_Oracle_Files/Resources/Private/secret.svg',
        'other case of the prefix' => 'ext:rust_oracle_files/Resources/Private/secret.svg',
        'space in front' => ' ' . self::EXTENSION . 'Private/secret.svg',
        'file beside the public ones' => self::EXTENSION . 'outside.svg',
        'path to a private file' => 'typo3conf/ext/rust_oracle_files/Resources/Private/secret.svg',
        'path to a private file with a slash' => '/typo3conf/ext/rust_oracle_files/Resources/Private/secret.svg',
        'path by a detour' => 'typo3conf/ext/rust_oracle_files/Resources/Public/../Private/secret.svg',
        'storage zero' => '0:/typo3conf/ext/rust_oracle_files/Resources/Private/secret.svg',
        'outside of the instance' => '../../../../../../../../../../../../etc/passwd',
        'file with a scheme' => 'file:///etc/passwd',
    ];

    public static function scenarios(): \Generator
    {
        foreach (self::PATHS as $name => $path) {
            $fluid = static fn(string $markup): array => ['FLUIDTEMPLATE', ['template = TEXT', 'template.value = ' . $markup]];
            $attribute = htmlspecialchars($path);
            $places = [
                $fluid('<f:image src="' . $attribute . '" alt="" />'),
                $fluid('<f:uri.image src="' . $attribute . '" />'),
                $fluid('<f:uri.resource path="' . $attribute . '" />'),
                $fluid('<f:asset.css identifier="a" href="' . $attribute . '" />'),
                $fluid('<f:link.typolink parameter="' . $attribute . '">link</f:link.typolink>'),
                ['TEXT', ['value = link', 'typolink.parameter = ' . $path]],
                ['IMAGE', ['file = ' . $path]],
                ['IMG_RESOURCE', ['file = ' . $path]],
                ['TEXT', ['data = path:' . $path]],
                ['TEXT', ['data = asset:' . $path]],
                ['TEXT', ['data = file:' . $path . ':name']],
                ['SVG', ['src = ' . $path]],
                ['SVG', ['src = ' . $path, 'renderMode = inline']],
            ];
            $typoScript = [];
            $steps = [];
            foreach ($places as $index => [$object, $lines]) {
                $type = 100 + $index;
                array_push($typoScript, 'type' . $type . ' = PAGE', 'type' . $type . '.typeNum = ' . $type, 'type' . $type . '.10 = ' . $object);
                foreach ($lines as $line) {
                    $typoScript[] = 'type' . $type . '.10.' . $line;
                }
                $steps[] = self::get_('/public?type=' . $type);
            }
            array_push($typoScript, 'type200 = PAGE', 'type200.typeNum = 200', 'type200.includeCSS.a = ' . $path, 'type200.10 = TEXT', 'type200.10.value = css');
            $steps[] = self::get_('/public?type=200');
            $steps[] = self::get_('/route.txt');
            yield 'files: ' . $name => self::scenario($steps, $typoScript, [], [], ['routes' => [['route' => 'route.txt', 'type' => 'asset', 'asset' => $path]]]);
        }

        $private = ['UPDATE sys_file_storage SET is_public = 0 WHERE uid = 1'];
        $files = [self::get_('/file'), self::get_('/file-with-fragment'), self::get_('/file-by-path'), self::get_('/folder')];
        $links = ['page >', 'page = PAGE'];
        foreach (['t3://file?uid=900', 't3://file?uid=900#x', 'fileadmin/readme.txt', 't3://folder?storage=1&identifier=/', '401', '402'] as $index => $link) {
            array_push($links, 'page.' . (10 + $index) . ' = TEXT', 'page.' . (10 + $index) . '.value = link', 'page.' . (10 + $index) . '.typolink.parameter = ' . $link, 'page.' . (10 + $index) . '.wrap = [|]');
        }
        yield 'storage: public' => self::scenario([...$files, self::get_('/public')], $links);
        yield 'storage: not public' => self::scenario([...$files, self::get_('/public')], $links, $private);
        yield 'storage: not public, absolute addresses' => self::scenario([...$files, self::get_('/public')], [...$links, 'config.forceAbsoluteUrls = 1'], $private);
        yield 'storage: offline' => self::scenario([$files[0], $files[1], $files[3], self::get_('/public')], $links, ['UPDATE sys_file_storage SET is_online = 0 WHERE uid = 1']);

        $hidden = [
            self::get_('/members'), self::get_('/hidden-member'), self::get_('/hidden-page'), self::get_('/deleted'), self::get_('/nowhere'), self::get_('/section'), self::get_('/section/below'), self::get_('/sysfolder'), self::get_('/spacer'),
            self::get_('/?id=3'), self::get_('/?id=410'), self::get_('/?id=411'), self::get_('/?id=999'), self::get_('/members?type=77'), self::get_('/members?foo=1&cHash=x'), self::get_('/de/members'), self::get_('/later'),
        ];
        $login = ['errorHandler' => 'LoginRedirect', 'loginRedirectTarget' => 't3://page?uid=2'];
        yield 'login: only for denied access' => self::scenario($hidden, [], [], [['errorCode' => 403] + $login]);
        yield 'login: for missing pages, too' => self::scenario($hidden, [], [], [['errorCode' => 403] + $login, ['errorCode' => 404] + $login]);
        yield 'login: for every error' => self::scenario($hidden, [], [], [['errorCode' => 0] + $login]);

        foreach (['420' => 'eID of another server', '421' => 'page of another server', '422' => 'file of this server by the name of another', '423' => 'this server'] as $uid => $name) {
            yield 'error page: ' . $name => self::scenario([self::get_('/nowhere'), self::get_('/error-' . $uid)], [], [], [['errorCode' => 404, 'errorHandler' => 'Page', 'errorContentSource' => 't3://page?uid=' . $uid]]);
        }

        yield 'redirects: parameters' => self::scenario([
            self::get_('/shortcut?type=0'), self::get_('/shortcut-to-login?type=0'), self::get_('/shortcut-to-login?type=0&foo=1'), self::get_('/shortcut-to-login?type=98'), self::get_('/shortcut-to-login?type='), self::get_('/shortcut-to-login?type[]=1'), self::get_('/shortcut-to-login?type=98abc'),
            self::get_('/?id=430'), self::get_('/?id=430&type=0'), self::get_('/shortcut-to-login?id=430&type=0'), self::get_('/shortcut-to-login?id=2'),
            self::get_('/shortcut-to-login?cHash=x'), self::get_('/shortcut-to-login?foo=1&cHash=x'), self::get_('/shortcut-to-login?logintype=login&user=a&pass=b'), self::get_('/shortcut-to-login?logintype=logout'),
            self::get_('/shortcut-to-login?return_url=https%3A%2F%2Fevil.example%2F&state=1'), self::get_('/shortcut-to-login?no_cache=1&MP=1-2&L=1'), self::get_('/shortcut-to-login?a=%22%3E%3Cscript%3E%0d%0aX:y'), self::get_('/shortcut-to-login?_language=1&__RequestToken=x'),
        ]);
    }

    private static function scenario(array $steps, array $typoScript = [], array $sql = [], array $handlers = [], array $site = []): array
    {
        return [$steps, [], $typoScript, $sql, ['oracle' => [
            $site + ['rootPageId' => 1, 'base' => 'http://website.local/'],
            [
                ['languageId' => 0, 'title' => 'English', 'base' => '/', 'locale' => 'en_US.UTF-8'],
                ['languageId' => 1, 'title' => 'German', 'base' => '/de/', 'locale' => 'de_DE.UTF-8', 'fallbackType' => 'fallback', 'fallbacks' => '0'],
            ],
            $handlers,
        ]]];
    }

    protected function setUp(): void
    {
        parent::setUp();
        foreach (new \RecursiveIteratorIterator(new \RecursiveDirectoryIterator(__DIR__ . '/Extensions/rust_oracle_files', \FilesystemIterator::SKIP_DOTS)) as $file) {
            touch($file->getPathname(), self::MTIME);
        }
    }

    protected function environment(): array
    {
        return ['mtime' => self::MTIME] + parent::environment();
    }

    protected function importFixtures(): void
    {
        parent::importFixtures();
        $files = $this->get(ConnectionPool::class)->getConnectionForTable('sys_file');
        $files->insert('sys_file', [
            'uid' => 900, 'pid' => 0, 'storage' => 1, 'type' => '1', 'identifier' => '/readme.txt', 'identifier_hash' => sha1('/readme.txt'), 'folder_hash' => sha1('/'),
            'extension' => 'txt', 'mime_type' => 'text/plain', 'name' => 'readme.txt', 'sha1' => sha1('Read me'), 'size' => 7, 'modification_date' => 1733400000, 'missing' => 0,
        ]);
        // An address of a file that is valid here, whatever the name of the server is
        $token = $this->get(HashService::class)->hmac('dumpFile|f|900', 'resourceStorageDumpFile', HashAlgo::SHA3_256);
        $dump = '?eID=dumpFile&t=f&f=900&token=' . $token;
        $pages = $this->get(ConnectionPool::class)->getConnectionForTable('pages');
        foreach ([
            400 => ['/file', 3, ['link' => 't3://file?uid=900']],
            401 => ['/file-with-fragment', 3, ['link' => 't3://file?uid=900#x']],
            402 => ['/file-by-path', 3, ['link' => 'fileadmin/readme.txt#x']],
            403 => ['/folder', 3, ['link' => 't3://folder?storage=1&identifier=/']],
            410 => ['/hidden-member', 1, ['hidden' => 1, 'fe_group' => '1']],
            411 => ['/hidden-page', 1, ['hidden' => 1]],
            412 => ['/deleted', 1, ['deleted' => 1, 'fe_group' => '1']],
            413 => ['/section', 6, []],
            414 => ['/section/below', 1, ['pid' => 413]],
            415 => ['/sysfolder', 254, []],
            416 => ['/spacer', 199, []],
            417 => ['/later', 1, ['starttime' => 2000000000, 'fe_group' => '1']],
            420 => ['/error-420', 3, ['link' => 'https://other.example/' . $dump]],
            421 => ['/error-421', 3, ['link' => 'https://other.example/public']],
            422 => ['/error-422', 3, ['link' => 'http://website.local.evil.example/' . $dump]],
            423 => ['/error-423', 3, ['link' => 'http://website.local/' . $dump]],
            430 => ['/shortcut-to-login', 4, ['shortcut' => 2]],
        ] as $uid => [$slug, $doktype, $fields]) {
            $pages->insert('pages', $fields + ['uid' => $uid, 'pid' => 1, 'sorting' => $uid * 256, 'title' => 'Page ' . $uid, 'slug' => $slug, 'doktype' => $doktype, 'fe_group' => '0', 'nav_hide' => 1]);
        }
    }
}
