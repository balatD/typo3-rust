<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Frontend;

use TYPO3\CMS\Core\Utility\GeneralUtility;

require_once __DIR__ . '/../../frontend/oracle/FrontendLoginOracleTest.php';
foreach (['Listeners', 'TitleProvider', 'NoProvider', 'SitemapProvider'] as $class) {
    if ($class === 'SitemapProvider' || !class_exists('TYPO3\\CMS\\RustOracleSeo\\' . $class, false)) {
        require_once __DIR__ . '/Extensions/rust_oracle_seo/Classes/' . $class . '.php';
    }
}

/**
 * Records what EXT:seo does with pages: canonical links, hreflang, meta tags with images, titles and
 * the sitemaps. The scenarios of its own functional tests are among them, with other uids and hosts.
 *
 * Each step says what its answer has to contain, or with a "!" must not contain, so that a scenario
 * that does something else fails here.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/seo/oracle/SeoOracleTest.php
 */
final class SeoOracleTest extends FrontendLoginOracleTest
{
    protected const FIXTURE = '../../../seo/tests/fixtures/seo.json';

    protected const LANGUAGE_PRESETS = [
        'EN' => ['id' => 0, 'title' => 'English', 'locale' => 'en_US.UTF8'],
        'DE' => ['id' => 1, 'title' => 'German', 'locale' => 'de_DE.UTF8', 'websiteTitle' => 'Webseite'],
        'DE-CH' => ['id' => 2, 'title' => 'Swiss German', 'locale' => 'de_CH.UTF8'],
        'NL' => ['id' => 3, 'title' => 'Dutch', 'locale' => 'nl_NL.UTF8'],
        'FR' => ['id' => 4, 'title' => 'French', 'locale' => 'fr_FR.UTF8'],
        'DA' => ['id' => 5, 'title' => 'Danish', 'locale' => 'da_DK.UTF8'],
        // The languages of the sitemap tests
        'FR1' => ['id' => 1, 'title' => 'French', 'locale' => 'fr_FR.UTF8'],
        'DE2' => ['id' => 2, 'title' => 'German', 'locale' => 'de_DE.UTF8'],
        'FR2' => ['id' => 2, 'title' => 'French', 'locale' => 'fr_FR.UTF8'],
        'DA3' => ['id' => 3, 'title' => 'Danish', 'locale' => 'da_DK.UTF8'],
    ];

    private const PROCESSOR_PATH = '/tmp/typo3-seo-oracle-processor/';

    protected array $coreExtensionsToLoad = ['seo'];

    protected array $testExtensionsToLoad = [
        'crates/frontend/oracle/Extensions/rust_oracle_login',
        'crates/seo/oracle/Extensions/rust_oracle_seo',
    ];

    private const TYPE = 1533906435;
    private const CANONICAL = '<link rel="canonical" href="';
    private const ALTERNATE = '<link rel="alternate" hreflang="';

    protected function setUp(): void
    {
        $this->configurationToUseInTestInstance['GFX'] = [
            'processor' => 'GraphicsMagick',
            'processor_path' => self::PROCESSOR_PATH,
        ];
        parent::setUp();
    }

    protected function importFixtures(): void
    {
        parent::importFixtures();
        foreach (['canonical', 'hreflang', 'meta', 'sitemap', 'access'] as $file) {
            $this->importCSVDataSet(__DIR__ . '/Fixtures/' . $file . '.csv');
        }
        $english = $this->buildDefaultLanguageConfiguration('EN', '/');
        $this->writeSiteConfiguration('canonical', $this->buildSiteConfiguration(301, 'http://canonical.local/') + [
            'routeEnhancers' => [
                'Item' => ['type' => 'Simple', 'routePath' => '/item/{item}', 'limitToPages' => [305, 304]],
                'Kind' => [
                    'type' => 'Simple',
                    'routePath' => '/kind/{kind}',
                    'limitToPages' => [305, 304],
                    'aspects' => ['kind' => ['type' => 'StaticValueMapper', 'map' => ['first' => '1']]],
                ],
            ],
        ], [
            $english,
            $this->buildLanguageConfiguration('DE', '/de/', ['EN']),
        ]);
        $this->writeSiteConfiguration('example', $this->buildSiteConfiguration(400, 'http://example.com/'), [$english]);
        $this->writeSiteConfiguration('dummy', $this->buildSiteConfiguration(500, '/'), [$english]);
        $this->writeSiteConfiguration('acme-com', $this->buildSiteConfiguration(1000, 'https://acme.com/'), [
            $english,
            $this->buildLanguageConfiguration('DE', '/de'),
            $this->buildLanguageConfiguration('DE-CH', '/de-ch', ['DE'], 'fallback'),
            $this->buildLanguageConfiguration('NL', '/nl'),
            $this->buildLanguageConfiguration('FR', 'https://fr.acme.com/base/'),
            $this->buildLanguageConfiguration('DA', '/da', ['EN'], 'free'),
        ]);
        $this->writeSiteConfiguration('meta', ['websiteTitle' => 'Website & <more>'] + $this->buildSiteConfiguration(800, 'http://meta.local/'), [
            $english,
            $this->buildLanguageConfiguration('DE', '/de/', ['EN']),
        ]);
        $this->writeSiteConfiguration('sitemap', $this->buildSiteConfiguration(2001, 'http://sitemap.local/'), [
            $english,
            $this->buildLanguageConfiguration('FR1', '/fr/'),
            $this->buildLanguageConfiguration('DE2', '/de/', ['FR1']),
        ], [], [], [
            // As in XmlSitemapContentSecurityPolicyTest
            'enforce' => [
                'inheritDefault' => true,
                'mutations' => [
                    ['mode' => 'extend', 'directive' => 'script-src', 'sources' => ["'strict-dynamic'"]],
                    ['mode' => 'extend', 'directive' => 'script-src-elem', 'sources' => ["'strict-dynamic'", 'https://cdn.example.org']],
                ],
            ],
        ]);
        $this->writeSiteConfiguration('access', $this->buildSiteConfiguration(3001, 'http://access.local/'), [
            $english,
            $this->buildLanguageConfiguration('DE', '/de/', ['EN']),
            $this->buildLanguageConfiguration('FR2', '/fr/'),
            $this->buildLanguageConfiguration('DA3', '/da/', ['EN'], 'free'),
        ], [], ['typo3/seo-sitemap']);
    }

    protected function provideFiles(): void
    {
        foreach (glob(__DIR__ . '/Fixtures/images/*.png') as $file) {
            copy($file, $this->instancePath . '/fileadmin/' . basename($file));
            touch($this->instancePath . '/fileadmin/' . basename($file), 1733400000);
        }
        $this->createWrapper();
    }

    /**
     * A wrapper of GraphicsMagick that logs its arguments and keeps its output.
     */
    private function createWrapper(): void
    {
        GeneralUtility::rmdir(self::PROCESSOR_PATH, true);
        GeneralUtility::mkdir_deep(self::PROCESSOR_PATH . 'calls/');
        file_put_contents(self::PROCESSOR_PATH . 'counter', '0');
        file_put_contents(self::PROCESSOR_PATH . 'gm', <<<'SH'
            #!/bin/sh
            dir=$(dirname "$0")
            n=$(cat "$dir/counter")
            echo $((n + 1)) > "$dir/counter"
            for argument in gm "$@"; do printf '%s\0' "$argument"; done > "$dir/calls/$n.argv"
            /usr/bin/gm "$@" > "$dir/calls/$n.stdout"
            status=$?
            echo "$status" > "$dir/calls/$n.status"
            cat "$dir/calls/$n.stdout"
            eval "last=\${$#}"
            if [ -f "$last" ]; then cp "$last" "$dir/calls/$n.out"; fi
            exit $status

            SH);
        chmod(self::PROCESSOR_PATH . 'gm', 0755);
    }

    protected function providedFiles(): array
    {
        $files = [];
        foreach (glob(__DIR__ . '/Fixtures/images/*.png') as $file) {
            $files['fileadmin/' . basename($file)] = ['source' => 'crates/seo/oracle/Fixtures/images/' . basename($file), 'mtime' => 1733400000];
        }
        $executions = [];
        $count = (int)file_get_contents(self::PROCESSOR_PATH . 'counter');
        for ($n = 0; $n < $count; $n++) {
            $call = self::PROCESSOR_PATH . 'calls/' . $n;
            $executions[] = [
                'argv' => explode("\0", rtrim((string)file_get_contents($call . '.argv'), "\0")),
                'status' => (int)file_get_contents($call . '.status'),
                'stdout' => (string)file_get_contents($call . '.stdout'),
                'output' => is_file($call . '.out') ? base64_encode((string)file_get_contents($call . '.out')) : null,
            ];
        }
        return ['files' => $files, 'executions' => $executions];
    }

    protected function environment(): array
    {
        $environment = parent::environment();
        foreach (['GFX', 'EXTCONF', 'EXTENSIONS'] as $section) {
            $environment['confVars'][$section] = $GLOBALS['TYPO3_CONF_VARS'][$section];
        }
        // Their addresses have the time of the file
        $root = rtrim(ORIGINAL_ROOT, '/');
        foreach ([
            'typo3/sysext/seo/Resources/Public/CSS/Sitemap.xsl',
            'crates/seo/oracle/Extensions/rust_oracle_seo/Resources/Public/Sitemap.xsl',
            'crates/seo/oracle/Extensions/rust_oracle_seo/Resources/Public/Plain.xsl',
        ] as $file) {
            $environment['mtimes'][$root . '/' . $file] = filemtime($root . '/' . $file);
        }
        $environment['metaTagHooks'] = array_values($GLOBALS['TYPO3_CONF_VARS']['SC_OPTIONS']['TYPO3\CMS\Frontend\Page\PageGenerator']['generateMetaTags']);
        return $environment;
    }

    protected function assertRecorded(array $steps): void
    {
        foreach ($steps as $index => $step) {
            if (!isset($step['url'])) {
                continue;
            }
            $what = $this->dataName() . ' #' . $index . ' ' . $step['url'];
            $response = $step['response'];
            self::assertSame($step['status'], $response['status'] ?? $response['exception']['code'], $what . "\n" . json_encode($response['exception'] ?? '') . substr($response['body'], 0, 3000));
            if (str_contains($this->dataName(), 'Content Security Policy')) {
                $policy = $response['headers']['Content-Security-Policy'][0];
                self::assertStringContainsString("script-src-elem 'self' https://cdn.example.org", $policy, $what);
                self::assertStringNotContainsString('strict-dynamic', $policy, $what);
            }
            foreach ($step['expected'] as $text) {
                if (str_starts_with($text, '!')) {
                    self::assertStringNotContainsString(substr($text, 1), $response['body'], $what);
                } else {
                    self::assertStringContainsString($text, $response['body'], $what);
                }
            }
        }
    }

    /**
     * A request with the status and the texts its answer has to have.
     */
    private static function page(string $url, array|string $expected = [], int $status = 200, array $options = []): array
    {
        return self::get_($url, $options) + ['status' => $status, 'expected' => (array)$expected];
    }

    /**
     * A sitemap with the hash of its parameters.
     */
    private static function sitemap(string $base, int $root, string $parameters = '', array|string $expected = [], int $status = 200, array $options = []): array
    {
        return self::page($base . '?{cHash:id=' . $root . '&type=' . self::TYPE . $parameters . '}', $expected, $status, $options);
    }

    private static function canonical(string $path, ?string $target, array $more = []): array
    {
        return self::page('http://canonical.local' . $path, [$target === null ? '!rel="canonical"' : self::CANONICAL . $target . '">', ...$more]);
    }

    /**
     * The class names come from a file, as a backslash in SQL means something else on each system.
     */
    public static function scenarios(): \Generator
    {
        foreach (self::allScenarios() as $name => $scenario) {
            $classes = 0;
            $typoScript = preg_replace('/= TYPO3\\\\.*\\\\(\w+)$/', '< oracleClasses.$1', $scenario[2] ?? [], -1, $classes);
            if ($classes > 0) {
                $scenario = [$scenario[0], $scenario[1], ["@import 'EXT:rust_oracle_seo/Configuration/classes.typoscript'", ...$typoScript], $scenario[3] ?? []];
            }
            yield $name => $scenario;
        }
    }

    private static function allScenarios(): \Generator
    {
        yield from self::canonicalScenarios();
        yield from self::hrefLangScenarios();
        yield from self::metaTagScenarios();
        yield from self::titleScenarios();
        yield from self::sitemapScenarios();
        yield from self::accessScenarios();
        yield from self::sitemapOptionScenarios();
    }

    private static function canonicalScenarios(): \Generator
    {
        $home = 'http://canonical.local';
        yield 'canonical: cases of EXT:seo' => [[
            self::canonical('/', $home . '/'),
            self::canonical('/dummy-1-2', $home . '/dummy-1-2'),
            self::canonical('/dummy-1-3', $home . '/dummy-1-3'),
            self::canonical('/dummy-1-4', $home . '/dummy-1-2'),
            self::canonical('/dummy-1-2-5', $home . '/dummy-1-2-5'),
            self::page($home . '/dummy-1-2-8', '!rel="canonical"', 404),
            self::canonical('/dummy-1-2-10', null),
            self::canonical('/dummy-1-2-11', $home . '/dummy-1-2-11'),
            self::canonical('/dummy-1-2-12', 'http://example.com/'),
            self::canonical('/dummy-1-2-11/subpage-of-new-root', 'http://example.com/subpage-of-new-root'),
            self::canonical('/dummy-1-2-12/subpage-of-new-root', 'http://example.com/subpage-of-new-root'),
            self::canonical('/dummy-1-2-13', null),
            self::canonical('/dummy-1-2-13/imprint', null),
            self::canonical('/no-canonical', null),
        ]];
        yield 'canonical: targets' => [[
            self::page($home . '/dummy-1-2-6', '!rel="canonical"', 404),
            self::canonical('/to-page', $home . '/dummy-1-2-5'),
            self::page($home . '/to-parameters', self::CANONICAL . $home . '/dummy-1-2-5?a=1'),
            self::canonical('/to-hidden', $home . '/to-hidden', ['!dummy-1-2-9']),
            self::canonical('/to-restricted', $home . '/to-restricted', ['!/restricted']),
            self::page($home . '/to-markup', [self::CANONICAL . 'https://example.org/?a=1&amp;b=', '!<script>alert']),
            self::page($home . '/to-script'),
            self::page($home . '/to-email'),
            self::canonical('/to-unknown', $home . '/to-unknown'),
            self::page($home . '/from-restricted', [], 403),
            self::canonical('/from-to-page', $home . '/dummy-1-2-5'),
            self::canonical('/from-plain', $home . '/dummy-1-2-5'),
            self::canonical('/from-itself', $home . '/from-itself'),
            self::canonical('/no-index-link', null),
            self::page($home . '/to-path', self::CANONICAL),
            self::canonical('/to-site', 'http://example.com/subpage-of-new-root'),
            self::canonical('/to-zero', $home . '/to-zero'),
            self::page($home . '/shortcut', [], 307),
        ]];
        yield 'canonical: languages' => [[
            self::canonical('/de/dummy-1-2-5-de', $home . '/de/dummy-1-2-5-de'),
            self::canonical('/de/zu-seite', 'https://de.example.org/'),
            self::canonical('/de/zu-parametern', null),
            self::canonical('/de/dummy-1-4', $home . '/dummy-1-2'),
            self::canonical('/de/from-plain', $home . '/de/dummy-1-2-5-de'),
            self::canonical('/de/from-to-page', 'https://de.example.org/'),
        ]];
        $parameters = static fn(int $status): array => [
            self::page($home . '/dummy-1-2-5?{cHash:id=305&foo=bar&list[a]=<b>"}', self::CANONICAL . $home . '/dummy-1-2-5">'),
            self::page($home . '/dummy-1-2-5/kind/first', self::CANONICAL . $home . '/dummy-1-2-5/kind/first">'),
            self::page($home . '/dummy-1-2-5/item/a%3Cb%3E?cHash=cc77d66264ce91af965057dc19a73699fc3c818a7d0167c169e8df319c2ebbac', self::CANONICAL . $home . '/dummy-1-2-5/item/a%3Cb%3E?cHash='),
            self::page($home . '/dummy-1-2-5/item/x', [], 404),
            self::page($home . '/de/dummy-1-2-5-de/kind/first', self::ALTERNATE . 'en-US" href="' . $home . '/dummy-1-2-5/kind/first">'),
            self::page($home . '/dummy-1-2-5?utm_source=evil&gclid=1', [self::CANONICAL . $home . '/dummy-1-2-5">', '!evil']),
            self::page($home . '/dummy-1-2-5', [self::CANONICAL . $home . '/dummy-1-2-5">', '!evil', '!foo']),
            self::page($home . '/dummy-1-2-5?foo=bar', [], 404),
            self::page($home . '/dummy-1-2-5?foo=bar&cHash=wrong', [], 404),
            self::page($home . '/dummy-1-2-5?keep=1&{cHash:id=305&foo=bar}', [], $status),
            self::page($home . '/dummy-1-2-5?type=98', [], 404),
            self::page($home . '/?id=305', []),
            self::page($home . '/dummy-1-4?{cHash:id=304&foo=bar}', self::CANONICAL . $home . '/dummy-1-2">'),
        ];
        yield 'canonical: parameters' => [$parameters(404)];
        yield 'canonical: parameters that stay' => [$parameters(200), ['FE' => [
            'additionalCanonicalizedUrlParameters' => ['keep', 'utm_source'],
            'cacheHash' => ['excludedParameters' => ['keep']],
        ]]];
        yield 'canonical: page types' => [[
            self::page($home . '/dummy-1-2-5?type=97', self::CANONICAL . $home . '/dummy-1-2-5?type=97">'),
            self::page($home . '/to-page?type=97', self::CANONICAL . $home . '/dummy-1-2-5">'),
        ], [], ['other = PAGE', 'other.typeNum = 97', 'other.10 = TEXT', 'other.10.value = Other']];
        yield 'canonical: XHTML' => [[
            self::page($home . '/dummy-1-2-5', 'rel="canonical" href="' . $home . '/dummy-1-2-5"/>'),
            self::page('https://acme.com/hello', '" href="https://acme.com/hello"/>'),
            self::page('http://meta.local/', '<meta property="og:title" content="OG title from page record" />'),
        ], [], ['config.doctype = xhtml_trans']];
        yield 'canonical: hosts' => [[
            self::page('http://evil.example/', 'Test'),
            self::page('http://good.example/', '!evil.example'),
            self::page('https://good.example/imprint', '!evil.example'),
            self::page('http://evil.example/imprint', '!good.example'),
        ], [], ['config.absRefPrefix = auto'], ['UPDATE pages SET is_siteroot = 1 WHERE uid = 500']];
        yield 'canonical: linkVars and absolute addresses' => [[
            self::page($home . '/dummy-1-2-5?{cHash:id=305&foo=bar}', self::CANONICAL . $home . '/dummy-1-2-5?foo=bar&amp;cHash='),
            self::page($home . '/to-page?{cHash:id=320&foo=bar}', self::CANONICAL),
        ], [], ['config.linkVars = foo(bar)', 'config.forceAbsoluteUrls = 1']];
        foreach (['describe', 'remove'] as $mode) {
            yield 'canonical: listener that will ' . $mode => [[
                self::page($home . '/dummy-1-2-5', $mode === 'remove' ? '!canonical"' : 'https://described.example/?url=http%3A%2F%2Fcanonical.local%2Fdummy-1-2-5&amp;page=305&amp;uid=305'),
                self::page($home . '/dummy-1-2-10', $mode === 'remove' ? '!canonical"' : 'code=1706104147'),
                self::page($home . '/no-canonical', $mode === 'remove' ? '!canonical"' : 'code=1706104146'),
                self::page($home . '/dummy-1-2-13', $mode === 'remove' ? '!canonical"' : 'url=&amp;page='),
                self::page($home . '/de/dummy-1-2-5-de', $mode === 'remove' ? '!canonical"' : 'title=Dummy+de'),
                self::page('https://acme.com/hello', $mode === 'remove' ? '!alternate' : self::ALTERNATE . 'xx-&lt;&quot;&amp;&gt;" href="https://described.example/?a=1&amp;b=&quot;5">'),
                self::page('https://acme.com/no-index', $mode === 'remove' ? '!alternate' : self::ALTERNATE . 'yy"'),
                self::page('https://acme.com/no-hreflang', '!alternate'),
            ], ['EXTCONF' => ['rust_oracle_seo' => $mode]]];
        }
    }

    private static function hrefLangScenarios(): \Generator
    {
        $tags = static fn(array $links): array => [
            ...array_map(static fn(string $language, string $url): string => self::ALTERNATE . $language . '" href="' . $url . '">', array_keys($links), $links),
            ...array_map(static fn(string $language): string => '!hreflang="' . $language . '"', array_values(array_diff(['en-US', 'de-DE', 'de-CH', 'nl-NL', 'fr-FR', 'da-DK', 'x-default'], array_keys($links)))),
        ];
        $home = 'https://acme.com';
        $hello = $tags(['en-US' => $home . '/hello', 'de-DE' => $home . '/de/willkommen', 'de-CH' => $home . '/de-ch/willkommen', 'nl-NL' => $home . '/nl/welkom', 'x-default' => $home . '/hello']);
        $contact = $tags(['de-DE' => $home . '/de/kontakt', 'de-CH' => $home . '/de-ch/kontakt']);
        $about = $tags(['en-US' => $home . '/about', 'de-DE' => $home . '/de/uber', 'x-default' => $home . '/about']);
        $products = $tags(['en-US' => $home . '/products', 'de-DE' => $home . '/de/produkte', 'de-CH' => $home . '/de-ch/produkte', 'x-default' => $home . '/products']);
        $steps = [
            self::page($home . '/', $tags(['en-US' => $home . '/', 'de-CH' => $home . '/de-ch/', 'x-default' => $home . '/'])),
            self::page($home . '/hello', $hello),
            self::page($home . '/de/willkommen', $hello),
            self::page($home . '/de-ch/willkommen', $hello),
            self::page($home . '/nl/welkom', $hello),
            self::page($home . '/contact', $contact),
            self::page($home . '/de/kontakt', $contact),
            self::page($home . '/about', $about),
            self::page($home . '/de-ch/uber', $about),
            self::page($home . '/products', $products),
            self::page($home . '/de-ch/produkte', $products),
            self::page($home . '/no-hreflang', $tags([])),
            self::page($home . '/de/kein-hreflang', $tags([])),
            self::page($home . '/mount', $tags([])),
            self::page($home . '/no-translation', $tags([])),
        ];
        yield 'hreflang: cases of EXT:seo' => [$steps];
        yield 'hreflang: without cache' => [$steps, [], ['config.no_cache = 1']];
        yield 'hreflang: translations nobody sees' => [[
            self::page($home . '/hidden-translations', $tags([])),
            self::page($home . '/no-index', $tags([])),
            self::page($home . '/de/kein-index', $tags([])),
            self::page($home . '/no-index-en', $tags([])),
            self::page($home . '/de/index-de'),
            self::page($home . '/de/nur-deutsch'),
            self::page($home . '/restricted-translation'),
            self::page($home . '/free', [self::ALTERNATE . 'da-DK" href="' . $home . '/da/fri">', self::ALTERNATE . 'fr-FR" href="https://fr.acme.com/base/libre', '!libre?a="<b>']),
            self::page('https://fr.acme.com/base/libre%3Fa%3D%22%3Cb%3E%26c%3D1', self::ALTERNATE . 'en-US" href="' . $home . '/free">'),
        ]];
        yield 'hreflang: parameters' => [[
            self::page($home . '/hello?{cHash:id=1100&foo=bar&list[a]=<b>"}', self::ALTERNATE . 'de-DE" href="' . $home . '/de/willkommen">'),
            self::page($home . '/hello?utm_source=evil', [...$hello, '!evil']),
            self::page($home . '/hello', [...$hello, '!foo']),
        ]];
        yield 'hreflang: other site' => [[
            self::page('http://canonical.local/dummy-1-2-5', [self::ALTERNATE . 'de-DE" href="http://canonical.local/de/dummy-1-2-5-de">', self::ALTERNATE . 'x-default"']),
            self::page('http://canonical.local/de/zu-seite', '!alternate'),
            self::page('http://example.com/', '!alternate'),
        ]];
        yield 'hreflang: turned off' => [[self::page($home . '/hello', '!alternate')], [], ['config.disableHrefLang = 1']];
        yield 'hreflang: preview of an administrator' => [[
            self::page($home . '/hello', $hello, 200, ['backendUser' => 1]),
            self::page($home . '/hidden-translations', '!later', 200),
        ]];
    }

    private static function metaTagScenarios(): \Generator
    {
        $home = 'http://meta.local';
        $first = self::page($home . '/', ['<meta name="description" content="Description from page record">', '<meta property="og:title" content="OG title from page record">', '<meta name="twitter:card" content="summary">']);
        foreach ([
            'description of TypoScript' => [['page.meta.description = From TypoScript'], ['"Description from page record"', '!From TypoScript'], '"From TypoScript"'],
            'description that replaces' => [['page.meta.description = From TypoScript', 'page.meta.description.replace = 1'], ['"From TypoScript"', '!Description from page record'], '"From TypoScript"'],
            'og:title of TypoScript' => [['page.meta.og:title = From TypoScript'], ['"OG title from page record"', '!From TypoScript'], '"From TypoScript"'],
            'og:title that replaces' => [['page.meta.og:title = From TypoScript', 'page.meta.og:title.replace = 1'], ['"From TypoScript"', '!OG title from page record'], '"From TypoScript"'],
            'twitter:card of TypoScript' => [['page.meta.twitter:card = summary_large_image'], ['"summary"', '!summary_large_image'], '"summary_large_image"'],
            'twitter:card that replaces' => [['page.meta.twitter:card = summary_large_image', 'page.meta.twitter:card.replace = 1'], ['"summary_large_image"', '!"summary"'], '"summary_large_image"'],
            'empty value that replaces' => [['page.meta.description =', 'page.meta.description.replace = 1'], '"Description from page record"', '!description'],
            'stdWrap of the pages above' => [['page.meta.og:title.data = levelfield:-1, og_title, slide'], '"OG title from page record"', '"OG title from page record"'],
            'robots of TypoScript' => [['page.meta.robots = noarchive', 'page.meta.og:image = https://example.org/image.png', 'page.meta.og:image:width = 5'], ['"noarchive"', 'og:image:width'], '"noarchive"'],
        ] as $name => [$typoScript, $withFields, $without]) {
            yield 'meta: ' . $name => [[
                self::page($home . '/', $withFields),
                self::page($home . '/without', $without),
                self::page($home . '/no-index', []),
            ], [], $typoScript];
        }
        yield 'meta: fields' => [[
            $first,
            self::page($home . '/without', ['!<meta name="description"', '!og:', '!twitter:', '!robots']),
            self::page($home . '/markup', ['content="D A &amp; B &lt;b&gt;&quot;x&quot;&lt;/b&gt;', 'content="summary&quot;&gt;&lt;x"', '!<b>']),
            self::page($home . '/no-index', ['<meta name="robots" content="noindex,follow">', '!canonical']),
            self::page($home . '/no-follow', ['<meta name="robots" content="index,nofollow">', 'canonical']),
            self::page($home . '/neither', ['<meta name="robots" content="noindex,nofollow">', '!canonical']),
            self::page($home . '/og-description', ['og:description', '<meta name="twitter:card" content="summary">']),
            self::page($home . '/card', '<meta name="twitter:card" content="summary_large_image">'),
            self::page($home . '/zeros', ['!description', '!og:', '!twitter:']),
            self::page($home . '/x', ['<meta name="twitter:title" content="X title">', '<meta name="twitter:card" content="summary">']),
            self::page($home . '/restricted', '!Secret', 403),
            self::page($home . '/hidden', '!Hidden description', 404),
            self::page($home . '/de/beides', ['"Beschreibung"', '"OG deutsch"', 'content="Deutsch"', '!content="English"']),
            self::page($home . '/de/ohne', '!description'),
            // From the cache
            $first,
            self::page($home . '/markup', ['content="D A &amp; B', '!<b>']),
        ]];
        $images = [
            [['600', '315'], ['600', '600']],
            [['600', '315'], ['600', '315']],
            [['1200', '630'], ['1200', '630']],
            [['2000', '1050'], ['2000', '1050']],
            [['2000', '1050'], ['2000', '2000']],
            [['600', '315'], ['600', '3000']],
            [['1143', '600'], ['2000', '400']],
        ];
        $steps = [];
        foreach ($images as $number => $sizes) {
            foreach (['-crop', ''] as $index => $suffix) {
                [$width, $height] = $sizes[$index];
                $steps[] = self::page($home . '/image-' . $number . $suffix, ['<meta property="og:image:width" content="' . $width . '">', '<meta property="og:image:height" content="' . $height . '">', '<meta property="og:image" content="' . $home . '/']);
            }
        }
        yield 'meta: sizes of images' => [$steps];
        yield 'meta: images' => [[
            self::page($home . '/images', ['First &quot;image&quot; &amp; &lt;b&gt;', 'Default &quot;alt&quot;', '!Hidden', 'X &amp; &quot;alt&quot;']),
            self::page($home . '/de/bilder', ['content="Bild"', '!First']),
            self::page($home . '/image-missing'),
            self::page($home . '/image-none', '!twitter:card'),
            self::page($home . '/image-x', ['twitter:image', '!og:image']),
            self::page($home . '/image-default-crop', 'content="600"'),
            self::page($home . '/images', 'First'),
        ]];
        yield 'meta: a text as image' => [[self::page($home . '/image-text')]];
        yield 'meta: images with a prefix' => [[
            self::page($home . '/image-1', 'content="https://cdn.example.org/fileadmin/'),
        ], [], ['config.absRefPrefix = https://cdn.example.org/']];
        yield 'meta: absolute addresses' => [[
            self::page($home . '/image-1', 'content="' . $home . '/fileadmin/'),
            self::page($home . '/image-0-crop', 'content="' . $home . '/fileadmin/_processed_/'),
        ], [], ['config.forceAbsoluteUrls = 1']];
    }

    private static function titleScenarios(): \Generator
    {
        $home = 'http://meta.local';
        $steps = static fn(string $seo, string $both, string $subtitle, string $plain): array => [
            self::page($home . '/seo-title', '<title>' . $seo),
            self::page($home . '/both-titles', '<title>' . $both),
            self::page($home . '/subtitle', '<title>' . $subtitle),
            self::page($home . '/without', '<title>' . $plain),
            self::page($home . '/zeros', '<title>'),
            self::page($home . '/markup', ['<title>', '!<b>']),
            self::page($home . '/de/beides', '<title>'),
            self::page($home . '/de/ohne', '<title>'),
            self::page($home . '/both-titles', '<title>' . $both),
        ];
        $site = 'Website &amp; &lt;more&gt;: ';
        yield 'title: SEO title' => [$steps($site . 'Title for search engines', $site . 'SEO first', $site . 'Subtitle', $site . 'Page without SEO fields')];
        yield 'title: order and separator' => [
            $steps('Title for search engines - ', 'SEO first - ', 'Subtitle - ', 'Page without SEO fields - '),
            [],
            ['config.pageTitleFirst = 1', 'config.pageTitleSeparator = -', 'config.pageTitleSeparator.noTrimWrap = | | |'],
        ];
        $provider = static fn(string $class, string $relation): array => [
            'config.pageTitleProviders.oracle.provider = ' . $class,
            'config.pageTitleProviders.oracle.' . $relation,
            'config.showWebsiteTitle = 0',
        ];
        $class = \TYPO3\CMS\RustOracleSeo\TitleProvider::class;
        yield 'title: provider before SEO' => [$steps('Title for search engines', 'Provided &lt;Subtitle&gt;', 'Provided &lt;Subtitle&gt;', 'Page without SEO fields'), [], $provider($class, 'before = seo')];
        yield 'title: provider after SEO' => [$steps('Title for search engines', 'SEO first', 'Provided &lt;Subtitle&gt;', 'Page without SEO fields'), [], $provider($class, 'after = seo') + [3 => 'config.pageTitleProviders.oracle.before = record']];
        yield 'title: class that is no provider' => [$steps('Title for search engines', 'SEO first', 'Subtitle', 'Page without SEO fields'), [], $provider(\TYPO3\CMS\RustOracleSeo\NoProvider::class, 'before = seo')];
        yield 'title: uncached content' => [$steps('Title for search engines', 'SEO first', 'Subtitle', 'Page without SEO fields'), [], [
            'config.showWebsiteTitle = 0',
            'page.20 = COA_INT',
            'page.20.10 = TEXT',
            'page.20.10.value = Uncached',
        ]];
        yield 'title: without title' => [[self::page($home . '/seo-title', '!Title for')], [], ['config.noPageTitle = 1']];
    }

    private const SITEMAP = 'http://sitemap.local/';

    private static function sitemapScenarios(): \Generator
    {
        $loc = static fn(string $path): string => '<loc>http://sitemap.local' . $path . '</loc>';
        $pages = static fn(string $base, array $expected, array $options = []): array => self::sitemap($base, 2001, '&tx_seo[sitemap]=pages', $expected, 200, $options);
        $english = $pages(self::SITEMAP, [
            $loc('/complete-entry'), '<changefreq>daily</changefreq>', '<priority>0.7</priority>', $loc('/only-changefreq'), $loc('/clean'),
            '!canonicalized-page', '!/no-index', '!hidden-in-default', '!/folder',
        ]);
        $french = $pages(self::SITEMAP . 'fr/', [$loc('/fr/dummy-1-2-fr'), '!/dummy-1-4']);
        $german = $pages(self::SITEMAP . 'de/', [$loc('/de/dummy-1-3-fr'), '!dummy-1-2-5-fr']);
        $index = self::sitemap(self::SITEMAP, 2001, '', ['<sitemapindex', 'tx_seo%5Bsitemap%5D=pages', 'tx_seo%5Bsitemap%5D=records&', '!page%5D']);
        yield 'sitemap: pages' => [[$index, $english, $french, $german, $english]];
        yield 'sitemap: pages hidden without translation' => [
            [$english, $french, $pages(self::SITEMAP . 'de/', [$loc('/de/dummy-1-2-5-fr'), '!dummy-1-3-fr'])],
            ['FE' => ['hidePagesIfNotTranslatedByDefault' => true]],
        ];
        yield 'sitemap: excluded pages' => [
            [$pages(self::SITEMAP, ['!' . $loc('/dummy-1-2'), '!dummy-1-2-5', '!dummy-1-2-6', $loc('/dummy-1-3')])],
            [],
            [],
            ["UPDATE sys_template SET constants = constants || '\nplugin.tx_seo.settings.xmlSitemap.sitemaps.pages.excludePagesRecursive = 2002' WHERE uid = 2001"],
        ];
        $records = static fn(string $base, string $name, array $expected): array => self::sitemap($base, 2001, '&tx_seo[sitemap]=' . $name, $expected);
        $category = static fn(int $id): string => 'tx_example_category%5Bid%5D=' . $id . '&amp;';
        yield 'sitemap: records' => [[
            $records(self::SITEMAP, 'records', [$category(1), $category(2), '<priority>0.5</priority>', '!' . $category(3), '!' . $category(4)]),
            $records(self::SITEMAP . 'fr/', 'records', ['http://sitemap.local/fr/?' . $category(3), '!' . $category(1), '!' . $category(4)]),
            $records(self::SITEMAP . 'de/', 'records', ['!<url>']),
            $records(self::SITEMAP, 'records_without_workspace_settings', ['tx_example_news%5Bid%5D=1&amp;', 'tx_example_news%5Bid%5D=2&amp;']),
            $records(self::SITEMAP, 'records_with_additional_where', [$category(1), '!' . $category(2)]),
            $records(self::SITEMAP, 'records_with_additional_where_starting_with_logical_operator', [$category(2), '!' . $category(1)]),
            $records(self::SITEMAP, 'content', ['<changefreq>hourly</changefreq>', '<priority>0.7</priority>']),
        ]];
        // The files do not exist, only their addresses matter
        $file = 'PKG:typo3/cms-seo:Resources/Public/Tests/Functional/Fixtures/XslFile%d.xsl';
        $setup = static fn(int $number): string => trim((string)file_get_contents(__DIR__ . '/../../../typo3/sysext/seo/Tests/Functional/Fixtures/sitemap-xsl' . $number . '.typoscript'));
        $xsl = static fn(string $index, string $pages, string $records): array => [
            self::sitemap(self::SITEMAP, 2001, '', $index),
            self::sitemap(self::SITEMAP, 2001, '&tx_seo[sitemap]=pages', $pages),
            self::sitemap(self::SITEMAP, 2001, '&tx_seo[sitemap]=records', $records),
        ];
        $none = '!xml-stylesheet';
        yield 'sitemap: XSL of the extension' => [$xsl('/CSS/Sitemap.xsl', '/CSS/Sitemap.xsl', '/CSS/Sitemap.xsl')];
        yield 'sitemap: XSL of everything' => [$xsl('XslFile1.xsl', 'XslFile1.xsl', 'XslFile1.xsl'), [], [$setup(1)]];
        yield 'sitemap: XSL of a type' => [$xsl('XslFile2.xsl', 'XslFile2.xsl', 'XslFile2.xsl'), [], [$setup(2)]];
        yield 'sitemap: XSL of a sitemap' => [$xsl('XslFile1.xsl', 'XslFile1.xsl', 'XslFile3.xsl'), [], [$setup(3)]];
        yield 'sitemap: no XSL' => [$xsl($none, $none, $none), [], ['plugin.tx_seo.config.xslFile =']];
        yield 'sitemap: no XSL for a sitemap' => [$xsl('XslFile1.xsl', 'XslFile1.xsl', $none), [], [$setup(1), 'plugin.tx_seo.config.xmlSitemap.sitemaps.records.config.xslFile =']];
        yield 'sitemap: XSL that cannot be found' => [[self::sitemap(self::SITEMAP, 2001, '', [], 1758884297)], [], ['plugin.tx_seo.config.xslFile = EXT:missing/Sitemap.xsl', 'config.contentObjectExceptionHandler = 0']];
        yield 'sitemap: XSL that is an address' => [[self::sitemap(self::SITEMAP, 2001, '', [], 1761032332)], [], ['plugin.tx_seo.config.xslFile = https://example.org/Sitemap.xsl', 'config.contentObjectExceptionHandler = 0']];
        $csp = ['SYS' => ['features' => ['security.frontend.enforceContentSecurityPolicy' => true]]];
        yield 'sitemap: Content Security Policy' => [[$english, $english, $index, $index], $csp];
        yield 'sitemap: Content Security Policy without cache' => [[$english, $index], $csp, ['config.no_cache = 1']];
        yield 'sitemap: Content Security Policy of an own XSL' => [
            $xsl('/Sitemap.xsl', '/Plain.xsl', 'XslFile1.xsl'),
            $csp,
            [
                'plugin.tx_seo.config.xslFile = EXT:rust_oracle_seo/Resources/Public/Sitemap.xsl',
                'plugin.tx_seo.config.xmlSitemap.sitemaps.pages.config.xslFile = EXT:rust_oracle_seo/Resources/Public/Plain.xsl',
                'plugin.tx_seo.config.xmlSitemap.sitemaps.records.config.xslFile = ' . sprintf($file, 1),
            ],
        ];
    }

    private const ACCESS = 'http://access.local/';

    /** Pages of the site that nobody finds in a sitemap. */
    private const NEVER = [
        '!/hidden<', '!/hidden-all', '!/future', '!/past', '!/deleted', '!/no-index<', '!/canonical', '!/shortcut', '!/folder<', '!/link', '!/mount', '!/separator', '!/hidden-in-default', '!/backend<',
    ];

    private static function accessScenarios(): \Generator
    {
        $loc = static fn(string $path): string => '<loc>http://access.local/' . $path . '</loc>';
        $english = static fn(array $expected, array $options = []): array => self::page(self::ACCESS . 'sitemap-type/pages/sitemap.xml', [$loc('visible'), $loc('no-index/below'), $loc('folder/page'), $loc('not-in-menus'), $loc('members/below'), $loc('now'), ...self::NEVER, ...$expected], 200, $options);
        $anonymous = ['!/members<', '!/premium', $loc('hide-at-login'), '!/any-login'];
        $index = self::page(self::ACCESS . 'sitemap.xml', ['<sitemapindex', $loc('sitemap-type/pages/sitemap.xml'), '!?type=']);
        yield 'access: pages for everybody' => [[
            $index,
            $english($anonymous),
            self::page(self::ACCESS . 'de/sitemap.xml', $loc('de/sitemap-type/pages/sitemap.xml')),
            self::page(self::ACCESS . 'de/sitemap-type/pages/sitemap.xml', [$loc('de/sichtbar'), $loc('de/nur-deutsch'), '!mitglieder', '!versteckt', '!spaeter', '!/hidden<', '!/premium']),
            self::page(self::ACCESS . 'fr/sitemap-type/pages/sitemap.xml', [$loc('fr/visible-fr'), $loc('fr/traduit'), '!/visible<', '!members']),
            self::page(self::ACCESS . 'da/sitemap-type/pages/sitemap.xml', '!/premium'),
            self::page(self::ACCESS . 'sitemap-type/unknown/sitemap.xml', [], 404),
            self::page(self::ACCESS . 'visible/sitemap.xml', '<sitemapindex'),
            self::page(self::ACCESS . 'visible/sitemap-type/pages/sitemap.xml', $loc('visible')),
            self::page(self::ACCESS . 'members/sitemap.xml', '!<sitemapindex', 403),
        ]];
        // Of the site with a login form
        $login = [
            "@import 'EXT:seo/Configuration/TypoScript/XmlSitemap/setup.typoscript'",
            'plugin.tx_seo.config.xmlSitemap.sitemaps.pages.config.rootPage = 3001',
            'plugin.tx_seo.config.xmlSitemap.sitemaps.pages.config.excludedDoktypes = 3,4,6,7,199,254',
            'plugin.tx_seo.config.xmlSitemap.sitemaps.pages.config.additionalWhere (',
            "{#no_index} = 0 AND {#canonical_link} = ''",
            ')',
            'plugin.tx_seo.config.xmlSitemap.sitemaps.records < plugin.tx_seo.config.xmlSitemap.sitemaps.pages',
            'plugin.tx_seo.config.xmlSitemap.sitemaps.records {',
            '  provider = TYPO3\CMS\Seo\XmlSitemap\RecordsXmlSitemapDataProvider',
            '  config >',
            '  config.table = tt_content',
            '  config.pid = 3018',
            '  config.url.pageId = 3002',
            '  config.url.fieldToParameterMap.uid = r',
            '}',
        ];
        $form = self::page('http://website.local/', '__RequestToken');
        $signIn = static fn(string $user): array => self::login($user) + ['status' => 200, 'expected' => ['logged in']];
        $pages = static fn(array $expected): array => self::sitemap('http://website.local/', 1, '&tx_seo[sitemap]=pages', [$loc('visible'), ...self::NEVER, ...$expected]);
        $records = static fn(array $expected): array => self::sitemap('http://website.local/', 1, '&tx_seo[sitemap]=records', ['?r=3301&amp;', '?r=3309&amp;', '!3302', '!3303', '!3304', '!3305', '!3310', '!3315', ...$expected]);
        yield 'access: pages for members' => [
            [
                $form,
                $pages($anonymous),
                $signIn('member'),
                $pages([$loc('members'), $loc('any-login'), '!/premium', '!/hide-at-login']),
                self::post(['logintype' => 'logout']) + ['status' => 200, 'expected' => []],
                $pages($anonymous),
                $signIn('premium'),
                $pages([$loc('members'), $loc('any-login'), $loc('premium'), $loc('premium/below')]),
                self::sitemap('http://website.local/', 1, '', '<sitemapindex'),
            ],
            [],
            $login,
        ];
        yield 'access: records' => [
            [$form, $records([]), $signIn('member'), $records([])],
            [],
            $login,
        ];
        yield 'access: preview of an administrator' => [
            [
                $pages($anonymous),
                self::sitemap('http://website.local/', 1, '&tx_seo[sitemap]=pages', $loc('visible'), 200, ['backendUser' => 1]),
                $pages(['backendUser' => ''] === [] ? [] : []),
            ],
            [],
            $login,
        ];
    }

    private static function sitemapOptionScenarios(): \Generator
    {
        $sitemap = static fn(string $parameters, array|string $expected = [], int $status = 200): array => self::sitemap(self::SITEMAP, 2001, $parameters, $expected, $status);
        $name = 'plugin.tx_seo.config.xmlSitemap.sitemaps.';
        $own = [
            $name . 'own.provider = ' . \TYPO3\CMS\RustOracleSeo\SitemapProvider::class,
            $name . 'own.config.count = 5',
            $name . 'none.provider = ' . \TYPO3\CMS\RustOracleSeo\SitemapProvider::class,
            $name . '7.provider = ' . \TYPO3\CMS\RustOracleSeo\SitemapProvider::class,
            $name . '7.config.count = 1',
        ];
        yield 'sitemap: provider of an extension' => [[
            $sitemap('', ['tx_seo%5Bsitemap%5D=own&', 'page%5D=1&', 'page%5D=2&', '!page%5D=3', '!=none', '!=7']),
            $sitemap('&tx_seo[sitemap]=own', ['?number=1&amp;a=&quot;&lt;b&gt;', '?number=2', '!number=3', 'a&lt;b']),
            $sitemap('&tx_seo[sitemap]=own&tx_seo[page]=1', ['?number=3', '!<loc></loc>']),
            $sitemap('&tx_seo[sitemap]=own&tx_seo[page]=2', '?number=5'),
            $sitemap('&tx_seo[sitemap]=own&tx_seo[page]=3', '!<url>'),
            $sitemap('&tx_seo[sitemap]=own&tx_seo[page]=-1', '?number=1'),
            $sitemap('&tx_seo[sitemap]=own&tx_seo[page]=abc', '?number=1'),
            $sitemap('&tx_seo[sitemap]=own&tx_seo[page]=1abc', '?number=3'),
            $sitemap('&tx_seo[sitemap]=none', '!<url>'),
            $sitemap('&tx_seo[sitemap]=7', '?number=1'),
            $sitemap('&tx_seo[sitemap][a]=own', '<sitemapindex'),
            $sitemap('&tx_seo[sitemap]=', '<sitemapindex'),
            $sitemap('&tx_seo[sitemap]=<script>', '!<script>', 404),
            $sitemap('&tx_seo[sitemap]=0', '!<sitemapindex', 404),
            self::page(self::SITEMAP . '?type=' . self::TYPE, '<sitemapindex'),
            self::page(self::SITEMAP . '?type=' . self::TYPE . '&tx_seo[sitemap]=own', '!number', 404),
            self::page(self::SITEMAP . '?type=' . self::TYPE . '&tx_seo[sitemap]=own&cHash=wrong', '!number', 404),
            self::page(self::SITEMAP . '?type=' . self::TYPE . '&utm_source=evil', ['<sitemapindex', '!evil']),
        ], [], $own];
        // The first answer is that of all sitemaps: without the check they have one entry in the cache
        yield 'sitemap: without the check of the hash' => [[
            self::page(self::SITEMAP . '?type=' . self::TYPE . '&tx_seo[sitemap]=own&tx_seo[page]=1', '?number=3'),
            self::page(self::SITEMAP . '?type=' . self::TYPE . '&tx_seo[sitemap]=own', '?number=3'),
            self::page(self::SITEMAP . '?type=' . self::TYPE),
        ], ['FE' => ['cacheHash' => ['enforceValidation' => false], 'pageNotFoundOnCHashError' => false, 'disableNoCacheParameter' => false]], $own];
        yield 'sitemap: own template and type' => [[
            $sitemap('&tx_seo[sitemap]=own', ['<plain type="' . self::TYPE . '" sitemapType="xmlSitemap"', '<item number="1"']),
            self::sitemap(self::SITEMAP, 2001, '&tx_seo[sitemap]=pages', '<urlset'),
            self::page(self::SITEMAP . '?type=96', ['<sitemapindex', 'type=96', '=second']),
            self::page(self::SITEMAP . '?{cHash:id=2001&type=96&tx_seo[sitemap]=second}', ['<plain type="96" sitemapType="otherSitemap"']),
            self::page(self::SITEMAP . '?{cHash:id=2001&type=96&tx_seo[sitemap]=pages}', [], 404),
        ], [], [
            ...$own,
            $name . 'own.config.template = Plain',
            $name . 'own.template = Missing',
            'plugin.tx_seo.view.templateRootPaths.20 = EXT:rust_oracle_seo/Resources/Private/Templates',
            'plugin.tx_seo.config.otherSitemap.sitemaps.second.provider = ' . \TYPO3\CMS\RustOracleSeo\SitemapProvider::class,
            'plugin.tx_seo.config.otherSitemap.sitemaps.second.config.count = 2',
            'plugin.tx_seo.config.otherSitemap.sitemaps.second.template = Plain',
            'other_sitemap < seo_sitemap',
            'other_sitemap.typeNum = 96',
            'other_sitemap.10.sitemapType = otherSitemap',
        ]];
        $thrown = ['config.contentObjectExceptionHandler = 0'];
        yield 'sitemap: class that is no provider' => [[
            $sitemap('', ['<sitemapindex', '!=wrong', '!=empty']),
            $sitemap('&tx_seo[sitemap]=wrong', [], 1535578522),
            $sitemap('&tx_seo[sitemap]=empty', [], 1535578522),
        ], [], [$name . 'wrong.provider = ' . \TYPO3\CMS\RustOracleSeo\NoProvider::class, $name . 'empty.config.x = 1', ...$thrown]];
        yield 'sitemap: table that does not exist' => [[
            $sitemap('&tx_seo[sitemap]=records', [], 1535576053),
            $sitemap('', [], 1535576053),
        ], [], [$name . 'records.config.table = tx_missing', ...$thrown]];
        yield 'sitemap: options of pages' => [[
            $sitemap('&tx_seo[sitemap]=pages', ['<loc>http://sitemap.local/dummy-1-3-8</loc>', '!clean', '!/dummy-1-3-9']),
            $sitemap('&tx_seo[sitemap]=all', ['/no-index</loc>', '/canonicalized-page</loc>', '!hidden-in-default']),
            $sitemap('&tx_seo[sitemap]=foreign', '<loc>https://acme.com/hello</loc>'),
            $sitemap('&tx_seo[sitemap]=hidden', ['/hidden/below</loc>', '!/hidden</loc>']),
            $sitemap('&tx_seo[sitemap]=restricted', '/members/below</loc>'),
        ], [], [
            $name . 'pages.config.rootPage = 2003',
            $name . 'pages.config.excludePagesRecursive = 2009, ,abc',
            $name . 'all.provider = TYPO3\CMS\Seo\XmlSitemap\PagesXmlSitemapDataProvider',
            $name . 'foreign < plugin.tx_seo.config.xmlSitemap.sitemaps.all',
            $name . 'foreign.config.rootPage = 1000',
            $name . 'hidden < plugin.tx_seo.config.xmlSitemap.sitemaps.all',
            $name . 'hidden.config.rootPage = 3003',
            $name . 'restricted < plugin.tx_seo.config.xmlSitemap.sitemaps.all',
            $name . 'restricted.config.rootPage = 3007',
            $name . 'foreign.config.additionalWhere = OR {#uid} = 1100',
        ]];
        yield 'sitemap: options of records' => [[
            $sitemap('&tx_seo[sitemap]=content', ['plugin%5Bid%5D=3311', 'plugin%5Btitle%5D=Below%20%3C%22%26%3E%20%C3%BC', 'plugin%5Baction%5D=show', '<priority>high</priority>', '<changefreq>&lt;b&gt;&amp;&quot;</changefreq>', '<lastmod>2023-11-14', 'http://access.local/visible?', '3312', '!3314']),
            $sitemap('&tx_seo[sitemap]=here', ['http://sitemap.local/?', '3314', '3301']),
            $sitemap('&tx_seo[sitemap]=hidden', '!<url>'),
            self::sitemap(self::SITEMAP . 'fr/', 2001, '&tx_seo[sitemap]=content', ['http://access.local/de/sichtbar?', '3310', '!=3301']),
        ], [], [
            $name . 'content.config {',
            '  pid = 3018',
            '  recursive = 1',
            '  additionalWhere = {#colPos} = {#colPos} AND header != \'Members\'',
            '  url.pageId = 3002',
            '  url.fieldToParameterMap >',
            '  url.fieldToParameterMap.uid = plugin[id]',
            '  url.fieldToParameterMap.header = plugin[title]',
            '  url.additionalGetParameters.plugin.action = show',
            '  url.additionalGetParameters.plugin.list.0 = a&b',
            '}',
            $name . 'here < plugin.tx_seo.config.xmlSitemap.sitemaps.content',
            $name . 'here.config >',
            $name . 'here.config.table = tt_content',
            $name . 'here.config.url.fieldToParameterMap.uid = r',
            $name . 'here.config.sortField = header',
            $name . 'here.config.pid = 3008,3018,3019',
            $name . 'hidden < plugin.tx_seo.config.xmlSitemap.sitemaps.content',
            $name . 'hidden.config.url.pageId = 3003',
            $name . "hidden.config.additionalWhere = fe_group = ''",
        ]];
        $rows = implode(',', array_map(static fn(int $uid): string => "($uid,2050,$uid,'N')", range(5001, 7001)));
        yield 'sitemap: more than a thousand records' => [[
            $sitemap('', ['?tx_seo%5Bsitemap%5D=many&', 'page%5D=1&amp;tx_seo%5Bsitemap%5D=many&', 'page%5D=2&amp;tx_seo%5Bsitemap%5D=many&', '!page%5D=3']),
            $sitemap('&tx_seo[sitemap]=many&tx_seo[page]=2', ['=7001', '!=7000', '!=5001']),
            $sitemap('&tx_seo[sitemap]=many&tx_seo[page]=1', ['=6001&', '=7000&', '!=6000&', '!=7001&']),
        ], [], [
            $name . 'many < plugin.tx_seo.config.xmlSitemap.sitemaps.records_without_workspace_settings',
            $name . 'many.config.pid = 2050',
            $name . 'many.config.url.fieldToParameterMap.uid = r',
        ], ['INSERT INTO sys_news (uid, pid, tstamp, title) VALUES ' . $rows]];
    }
}
