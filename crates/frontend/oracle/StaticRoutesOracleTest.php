<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Frontend;

use TYPO3\CMS\Core\Cache\Backend\Typo3DatabaseBackend;
use TYPO3\CMS\RustOracleLogin\ErrorPageServer;

require_once __DIR__ . '/FrontendLoginOracleTest.php';
require_once __DIR__ . '/WebRequests.php';

/**
 * Records the static routes of a site: texts, addresses, files and assets, with what is no target.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/frontend/oracle/StaticRoutesOracleTest.php
 */
final class StaticRoutesOracleTest extends FrontendLoginOracleTest
{
    use WebRequests;

    protected const FIXTURE = 'static-routes.json';

    protected array $configurationToUseInTestInstance = [
        'SYS' => ['caching' => ['cacheConfigurations' => ['pages' => ['backend' => Typo3DatabaseBackend::class]]]],
        'HTTP' => ['handler' => ['oracle' => ErrorPageServer::class . '::create']],
    ];

    public static function scenarios(): \Generator
    {
        $other = 'https://external.example/';
        $routes = [
            'text' => ['type' => 'staticText', 'content' => "User-agent: *\n"],
            'empty text' => ['type' => 'staticText', 'content' => ''],
            'text without content' => ['type' => 'staticText'],
            'address' => ['type' => 'uri', 'source' => $other . 'ok'],
            'plain text' => ['type' => 'uri', 'source' => $other . 'plain'],
            'address without a type' => ['type' => 'uri', 'source' => $other . 'untyped'],
            'address without content' => ['type' => 'uri', 'source' => $other . 'empty'],
            'moved address' => ['type' => 'uri', 'source' => $other . 'moved'],
            'headers of the request' => ['type' => 'uri', 'source' => $other . 'headers?a=b'],
            'file' => ['type' => 'uri', 'source' => 't3://file?uid=1'],
            'unknown file' => ['type' => 'uri', 'source' => 't3://file?uid=99'],
            'mail address' => ['type' => 'uri', 'source' => 'mailto:mail@example.com'],
            'folder' => ['type' => 'uri', 'source' => 't3://folder?storage=1&identifier=/docs/'],
            'extension' => ['type' => 'asset', 'asset' => 'EXT:core/Resources/Public/Icons/Extension.svg'],
            'private file of an extension' => ['type' => 'asset', 'asset' => 'EXT:core/Resources/Private/Templates/PageRenderer.html'],
            'stored file' => ['type' => 'asset', 'asset' => 'fileadmin/readme.txt'],
            'missing file' => ['type' => 'asset', 'asset' => 'EXT:core/Resources/Public/missing.svg'],
            'missing stored file' => ['type' => 'asset', 'asset' => 'fileadmin/missing.txt'],
            'file outside of resources' => ['type' => 'asset', 'asset' => 'typo3conf/system/settings.php'],
            'detour' => ['type' => 'asset', 'asset' => 'EXT:core/Resources/Public/../../../../../typo3conf/system/settings.php'],
            'absolute path' => ['type' => 'asset', 'asset' => '/etc/passwd'],
            'address as asset' => ['type' => 'asset', 'asset' => $other . 'ok'],
            'nothing as asset' => ['type' => 'asset', 'asset' => ''],
            'no asset' => ['type' => 'asset'],
            'unknown type' => ['type' => 'other'],
            'no type' => ['content' => 'x'],
        ];
        foreach ($routes as $name => $route) {
            yield 'route: ' . $name => self::scenario([$route + ['route' => 'my-route.txt']], [
                self::get_('/my-route.txt'),
                self::get_('/my-route.txt?a=b'),
                self::get_('/my-route.txt', ['method' => 'HEAD']),
                self::get_('/my-route'),
            ]);
        }
        $text = static fn(?string $route): array => ['route' => $route, 'type' => 'staticText', 'content' => 'Text of ' . $route];
        yield 'several routes' => self::scenario([$text('first.txt'), $text('/second.txt'), $text(''), $text(null), $text('dir/third.txt'), $text('first.txt'), $text('public')], [
            self::get_('/first.txt'), self::get_('/second.txt'), self::get_('/dir/third.txt'), self::get_('/'), self::get_('/public'), self::get_('/de/first.txt'), self::get_('/FIRST.txt'), self::get_('/first.txt/'),
        ]);
        yield 'site in a directory' => self::scenario([$text('first.txt')], [
            self::get_('/sub/first.txt'), self::get_('/first.txt'), self::get_('/sub/'),
        ], 'http://website.local/sub/');
    }

    private static function scenario(array $routes, array $steps, string $base = 'http://website.local/'): array
    {
        $languages = [
            ['languageId' => 0, 'title' => 'English', 'navigationTitle' => '', 'base' => '/', 'locale' => 'en_US.UTF8', 'flag' => 'global'],
            ['languageId' => 1, 'title' => 'Deutsch', 'navigationTitle' => '', 'base' => '/de/', 'locale' => 'de_DE.UTF8', 'flag' => 'global', 'fallbackType' => 'fallback', 'fallbacks' => '0'],
        ];
        return [$steps, [], [], [], ['oracle' => [['rootPageId' => 1, 'base' => $base, 'routes' => $routes], $languages]]];
    }
}
