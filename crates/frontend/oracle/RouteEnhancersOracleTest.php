<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Frontend;

use TYPO3\CMS\Core\Cache\Backend\Typo3DatabaseBackend;

require_once __DIR__ . '/FrontendLoginOracleTest.php';
require_once __DIR__ . '/WebRequests.php';

/**
 * Records requests to and links to addresses of route enhancers and aspects, as the documentation of TYPO3 shows them for
 * news and shops ("Advanced routing configuration (for extensions)").
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/frontend/oracle/RouteEnhancersOracleTest.php
 */
final class RouteEnhancersOracleTest extends FrontendLoginOracleTest
{
    use WebRequests;

    protected const FIXTURE = 'route-enhancers.json';

    protected array $testExtensionsToLoad = [
        'crates/frontend/oracle/Extensions/rust_oracle_login',
    ];

    protected array $configurationToUseInTestInstance = [
        'SYS' => ['caching' => ['cacheConfigurations' => ['pages' => ['backend' => Typo3DatabaseBackend::class]]]],
    ];

    private const NEWS = [
        'type' => 'Extbase',
        'extension' => 'News',
        'plugin' => 'Pi1',
        'routes' => [
            ['routePath' => '/', '_controller' => 'News::list'],
            ['routePath' => '/page-{page}', '_controller' => 'News::list', '_arguments' => ['page' => 'currentPage']],
            ['routePath' => '/{news-title}', '_controller' => 'News::detail', '_arguments' => ['news-title' => 'news']],
            ['routePath' => '/{category-name}', '_controller' => 'News::list', '_arguments' => ['category-name' => 'overwriteDemand/categories']],
            ['routePath' => '/archive/{year}/{month}', '_controller' => 'News::archive', '_arguments' => ['year' => 'overwriteDemand/year', 'month' => 'overwriteDemand/month'], 'requirements' => ['year' => '\\d{4}']],
        ],
        'defaultController' => 'News::list',
        'defaults' => ['page' => '1', 'month' => ''],
        'aspects' => [
            'page' => ['type' => 'StaticRangeMapper', 'start' => '1', 'end' => '100'],
            'news-title' => ['type' => 'PersistedAliasMapper', 'tableName' => 'pages', 'routeFieldName' => 'slug', 'routeValuePrefix' => '/'],
            'category-name' => ['type' => 'StaticValueMapper', 'map' => ['red' => 10, 'blue things' => 20], 'localeMap' => [['locale' => 'de_.*', 'map' => ['rot' => 10, 'blau' => 20]]]],
            'month' => ['type' => 'StaticValueMapper', 'map' => ['january' => '01', 'february' => '02'], 'localeMap' => [['locale' => 'de_DE.*', 'map' => ['januar' => '01', 'februar' => '02']]]],
        ],
    ];

    private static function scenario(array $enhancers, array $requests, array $links, array $site = [], array $configuration = []): array
    {
        $typoScript = [
            'page >', 'page = PAGE', 'plain = PAGE', 'plain.typeNum = 98', 'plain.10 = TEXT', 'plain.10.value = plain',
            // What arrived
            'page.10 = COA_INT',
        ];
        foreach ([
            'GP:tx_news_pi1|controller', 'GP:tx_news_pi1|action', 'GP:tx_news_pi1|news', 'GP:tx_news_pi1|currentPage', 'GP:tx_news_pi1|overwriteDemand|categories', 'GP:tx_news_pi1|overwriteDemand|year', 'GP:tx_news_pi1|overwriteDemand|month',
            'GP:product', 'GP:variant', 'GP:tx_shop|product', 'GP:tx_shop|category', 'GP:tx_shop|filter|color', 'GP:type', 'GP:cHash', 'getenv:REQUEST_URI', 'request:routing|pageId', 'request:routing|product', 'request:routing|tx_shop|product',
            'request:routing|pageType', 'request:routing|arguments|product', 'request:routing|routeArguments|tx_shop|product', 'request:routing|queryArguments|product', 'request:routing|staticArguments|tx_news_pi1|currentPage', 'request:routing|arguments', 'request:routing|PAGEID',
            'request:language|languageId', 'request:language|title', 'request:language|locale|name', 'request:language|base', 'request:site|identifier', 'request:site|rootPageId', 'request:site|configuration|base', 'request:site|base',
            'request:normalizedParams|httpHost', 'request:normalizedParams|requestUri', 'request:normalizedParams|siteUrl', 'request:method', 'request:queryParams|product', 'request:uri', 'request:frontend.page.information|id', 'request:frontend.page.information|pageRecord|title',
        ] as $index => $data) {
            array_push($typoScript, 'page.10.' . (10 + $index) . ' = TEXT', 'page.10.' . (10 + $index) . '.data = ' . $data, 'page.10.' . (10 + $index) . '.htmlSpecialChars = 1', 'page.10.' . (10 + $index) . '.wrap = [|]');
        }
        $typoScript[] = 'page.20 = COA';
        foreach ($links as $index => $link) {
            [$page, $parameters, $options] = $link + [2, '', []];
            $name = 'page.20.' . (10 + $index);
            array_push($typoScript, $name . ' = TEXT', $name . '.value = ' . $index, $name . '.wrap = <p>|</p>', $name . '.typolink.parameter = ' . $page, $name . '.typolink.additionalParams = ' . $parameters);
            foreach ($options as $option) {
                $typoScript[] = $name . '.typolink.' . $option;
            }
        }
        return [
            array_map(static fn(string $path): array => self::get_($path), ['/', '/de/', ...$requests]),
            $configuration,
            $typoScript,
            [],
            ['oracle' => [
                $site + ['rootPageId' => 1, 'base' => 'http://website.local/', 'routeEnhancers' => $enhancers],
                [
                    ['languageId' => 0, 'title' => 'English', 'base' => '/', 'locale' => 'en_US.UTF-8'],
                    ['languageId' => 1, 'title' => 'German', 'base' => '/de/', 'locale' => 'de_DE.UTF-8', 'fallbackType' => 'fallback', 'fallbacks' => '0'],
                ],
            ]],
        ];
    }

    public static function scenarios(): \Generator
    {
        $news = '&tx_news_pi1[controller]=News';
        yield 'news' => self::scenario(['NewsPlugin' => self::NEWS], [
            '/public/', '/public', '/public/page-2', '/public/page-1', '/public/page-101', '/public/page-x', '/public/members', '/public/child', '/public/missing', '/public/red', '/public/blue%20things', '/public/rot', '/de/public/rot', '/de/public/red',
            '/public/archive/2024/january', '/public/archive/2024', '/public/archive/24/january', '/de/public/archive/2024/januar', '/de/public/archive/2024/january', '/public/archive/2024/january?foo=1', '/public/page-2?cHash=x', '/public/page-2/', '/public/PAGE-2', '/members/page-2',
            '/public?tx_news_pi1%5Baction%5D=detail&tx_news_pi1%5Bcontroller%5D=News&tx_news_pi1%5Bnews%5D=3',
        ], [
            [2, $news . '&tx_news_pi1[action]=list'], [2, $news . '&tx_news_pi1[action]=list&tx_news_pi1[currentPage]=2'], [2, $news . '&tx_news_pi1[action]=list&tx_news_pi1[currentPage]=1'], [2, $news . '&tx_news_pi1[action]=list&tx_news_pi1[currentPage]=200'],
            [2, $news . '&tx_news_pi1[action]=detail&tx_news_pi1[news]=3'], [2, $news . '&tx_news_pi1[action]=detail&tx_news_pi1[news]=14'], [2, $news . '&tx_news_pi1[action]=detail&tx_news_pi1[news]=999'], [2, $news . '&tx_news_pi1[action]=detail'], [2, $news . '&tx_news_pi1[action]=detail&tx_news_pi1[news]=x"<'],
            [2, $news . '&tx_news_pi1[action]=list&tx_news_pi1[overwriteDemand][categories]=10'], [2, $news . '&tx_news_pi1[action]=list&tx_news_pi1[overwriteDemand][categories]=20'], [2, $news . '&tx_news_pi1[action]=list&tx_news_pi1[overwriteDemand][categories]=30'],
            [2, $news . '&tx_news_pi1[action]=archive&tx_news_pi1[overwriteDemand][year]=2024&tx_news_pi1[overwriteDemand][month]=01'], [2, $news . '&tx_news_pi1[action]=archive&tx_news_pi1[overwriteDemand][year]=2024'], [2, $news . '&tx_news_pi1[action]=archive&tx_news_pi1[overwriteDemand][year]=24&tx_news_pi1[overwriteDemand][month]=01'],
            [2, $news . '&tx_news_pi1[action]=list&tx_news_pi1[currentPage]=2&foo=bar'], [2, $news . '&tx_news_pi1[action]=list&tx_news_pi1[currentPage]=2', ['language = 1']], [2, $news . '&tx_news_pi1[action]=list&tx_news_pi1[currentPage]=2', ['forceAbsoluteUrl = 1', 'section = c1']], [2, $news . '&tx_news_pi1[action]=other&tx_news_pi1[x]=1'], [1, $news . '&tx_news_pi1[action]=list&tx_news_pi1[currentPage]=3'],
        ]);
        yield 'news on one page' => self::scenario(['NewsPlugin' => ['limitToPages' => [2, 5]] + self::NEWS], ['/public/page-2', '/hide-at-login/page-2', '/content-from/page-2', '/page-2'], [
            [2, $news . '&tx_news_pi1[action]=list&tx_news_pi1[currentPage]=2'], [5, $news . '&tx_news_pi1[action]=list&tx_news_pi1[currentPage]=2'], [12, $news . '&tx_news_pi1[action]=list&tx_news_pi1[currentPage]=2'],
        ]);
        $simple = ['type' => 'Simple', 'routePath' => '/show/{product}/{variant}', 'defaults' => ['variant' => ''], 'requirements' => ['product' => '[0-9]{1,3}', 'variant' => '[a-z]*']];
        yield 'simple' => self::scenario(['Products' => $simple], ['/public/show/12/red', '/public/show/12', '/public/show/12/', '/public/show/1234', '/public/show/12/RED', '/public/show', '/public?product=12', '/public/show/12?product=13'], [
            [2, '&product=12&variant=red'], [2, '&product=12'], [2, '&product=1234'], [2, '&product=12&variant=RED'], [2, '&variant=red'], [2, '&product=12&other=1'],
        ]);
        yield 'simple with arguments' => self::scenario(['Products' => ['routePath' => '/show/{id}', '_arguments' => ['id' => 'product'], 'requirements' => []] + $simple], ['/public/show/12', '/public/show/a%2Fb', '/public/show/%C3%A4', '/public/show/%3Cscript%3E'], [
            [2, '&product=12'], [2, '&product=a/b'], [2, '&product=ä<b>'],
        ]);
        $plugin = ['type' => 'Plugin', 'namespace' => 'tx_shop', 'routePath' => '/{category}/{product}', 'aspects' => [
            'category' => ['type' => 'StaticValueMapper', 'map' => ['shoes' => '1', 'hats' => '2']],
            'product' => ['type' => 'PersistedPatternMapper', 'tableName' => 'tt_content', 'routeFieldPattern' => '^(?P<header>.+)-(?P<uid>\\d+)$', 'routeFieldResult' => '{header}-{uid}'],
        ]];
        yield 'plugin' => self::scenario(['Shop' => $plugin], ['/public/shoes/Everybody-1', '/public/hats/Public%20content-7', '/public/shoes/Other-1', '/public/coats/Everybody-1', '/public/shoes/Everybody', '/public/shoes/Members%20content-8', '/de/public/shoes/Everybody-1'], [
            [2, '&tx_shop[category]=1&tx_shop[product]=1'], [2, '&tx_shop[category]=2&tx_shop[product]=7'], [2, '&tx_shop[category]=3&tx_shop[product]=1'], [2, '&tx_shop[category]=1&tx_shop[product]=999'], [2, '&tx_shop[category]=1'], [2, '&tx_shop[category]=1&tx_shop[product]=1&tx_shop[filter][color]=red'],
        ]);
        yield 'plugin with nested arguments' => self::scenario(['Shop' => ['routePath' => '/{color}/{product}', '_arguments' => ['color' => 'filter/color'], 'aspects' => [], 'requirements' => ['color' => '[a-z]+', 'product' => '\\d+']] + $plugin], ['/public/red/12', '/public/RED/12', '/public/red/x'], [
            [2, '&tx_shop[filter][color]=red&tx_shop[product]=12'], [2, '&tx_shop[filter][color]=RED&tx_shop[product]=12'],
        ]);
        yield 'locale modifier' => self::scenario(['Shop' => ['type' => 'Plugin', 'namespace' => 'tx_shop', 'routePath' => '/{label}/{product}', 'requirements' => ['product' => '\\d+'], 'aspects' => ['label' => ['type' => 'LocaleModifier', 'default' => 'product', 'localeMap' => [['locale' => 'de_.*', 'value' => 'produkt']]]]]], ['/public/product/1', '/public/produkt/1', '/de/public/produkt/1', '/de/public/product/1'], [
            [2, '&tx_shop[product]=1'], [2, '&tx_shop[product]=1', ['language = 1']],
        ]);
        $alias = ['type' => 'PersistedAliasMapper', 'tableName' => 'pages', 'routeFieldName' => 'slug'];
        yield 'alias with a fallback' => self::scenario(['Shop' => ['type' => 'Plugin', 'namespace' => 'tx_shop', 'routePath' => '/{product}', 'aspects' => ['product' => $alias + ['routeValuePrefix' => '/', 'fallbackValue' => null]]]], ['/public/members', '/public/unknown', '/public/child', '/de/public/oeffentlich', '/de/public/members'], [
            [2, '&tx_shop[product]=3'], [2, '&tx_shop[product]=2', ['language = 1']], [2, '&tx_shop[product]=9'],
        ]);
        yield 'alias with slashes' => self::scenario(['Shop' => ['type' => 'Plugin', 'namespace' => 'tx_shop', 'routePath' => '/item{product}', 'requirements' => ['product' => '.+'], 'aspects' => ['product' => $alias]]], ['/public/item/members', '/public/item/public/child', '/public/item/unknown'], [
            [2, '&tx_shop[product]=3'], [2, '&tx_shop[product]=14'],
        ]);
        $types = ['type' => 'PageType', 'default' => '/', 'index' => '', 'map' => ['/' => 0, 'plain.html' => 98, 'feed.xml' => 9818]];
        yield 'page types' => self::scenario(['PageTypeSuffix' => $types], ['/public', '/public/', '/public/plain.html', '/public/feed.xml', '/plain.html', '/public?type=98', '/public/other.html', '/de/public/plain.html'], [
            [2, ''], ['2,98'], ['1,98'], ['2,97'], ['2,98', '&a=b'], [14, ''],
        ]);
        $suffix = ['type' => 'PageType', 'default' => '.html', 'index' => 'index', 'map' => ['.html' => 0, '.txt' => 98]];
        yield 'page types with a suffix and news' => self::scenario(['NewsPlugin' => self::NEWS, 'PageTypeSuffix' => $suffix], ['/index.html', '/public.html', '/public.txt', '/public', '/public/page-2.html', '/public/page-2.txt', '/public/page-2', '/public/members.html', '/de/public.html', '/public/index.html'], [
            [1, ''], [2, ''], ['2,98'], [2, $news . '&tx_news_pi1[action]=list&tx_news_pi1[currentPage]=2'], ['2,98', $news . '&tx_news_pi1[action]=list&tx_news_pi1[currentPage]=2'], [2, $news . '&tx_news_pi1[action]=detail&tx_news_pi1[news]=3'], [2, $news . '&tx_news_pi1[action]=list'],
        ]);
        yield 'several enhancers' => self::scenario(['Products' => $simple, 'NewsPlugin' => self::NEWS, 'Shop' => $plugin, 'PageTypeSuffix' => $types], ['/public/show/12/red', '/public/page-2', '/public/shoes/Everybody-1', '/public/page-2/plain.html'], [
            [2, '&product=12&variant=red'], [2, '&product=12&tx_shop[category]=1&tx_shop[product]=1'], [2, $news . '&tx_news_pi1[action]=list&tx_news_pi1[currentPage]=2&product=5'],
        ]);
        foreach ([
            'unknown type' => ['X' => ['type' => 'Unknown', 'routePath' => '/{a}']],
            'unknown aspect' => ['X' => ['type' => 'Simple', 'routePath' => '/{a}', 'aspects' => ['a' => ['type' => 'Unknown']]]],
            'without a type' => ['X' => ['routePath' => '/{a}']],
            'without a path' => ['X' => ['type' => 'Simple']],
            'aspect without a table' => ['X' => ['type' => 'Simple', 'routePath' => '/{product}', 'aspects' => ['product' => ['type' => 'PersistedAliasMapper']]]],
            'aspect with a missing table' => ['X' => ['type' => 'Simple', 'routePath' => '/{product}', 'aspects' => ['product' => ['type' => 'PersistedAliasMapper', 'tableName' => 'tx_missing', 'routeFieldName' => 'slug']]]],
            'large range' => ['X' => ['type' => 'Simple', 'routePath' => '/{product}', 'aspects' => ['product' => ['type' => 'StaticRangeMapper', 'start' => '1', 'end' => '2000']]]],
            'range of letters' => ['X' => ['type' => 'Simple', 'routePath' => '/{product}', 'aspects' => ['product' => ['type' => 'StaticRangeMapper', 'start' => 'a', 'end' => 'f']]]],
            'two equal enhancers' => ['X' => ['type' => 'Simple', 'routePath' => '/{product}'], 'Y' => ['type' => 'Simple', 'routePath' => '/{variant}']],
        ] as $name => $enhancers) {
            yield 'configuration: ' . $name => self::scenario($enhancers, ['/public/c', '/public'], [[2, '&product=c'], [2, '&variant=c'], [2, '']]);
        }
        yield 'without checking the cHash' => self::scenario(['Products' => ['requirements' => []] + $simple], ['/public/show/12/red', '/public/show/x/y', '/public?product=12'], [[2, '&product=12&variant=red']], [], ['FE' => ['cacheHash' => ['enforceValidation' => false], 'pageNotFoundOnCHashError' => false]]);
    }
}
