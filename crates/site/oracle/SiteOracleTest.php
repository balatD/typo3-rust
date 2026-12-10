<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Site;

use PHPUnit\Framework\Attributes\DataProvider;
use PHPUnit\Framework\Attributes\Test;
use Psr\Log\NullLogger;
use Symfony\Component\ExpressionLanguage\SyntaxError;
use Symfony\Component\Yaml\Yaml;
use TYPO3\CMS\Core\Cache\CacheManager;
use TYPO3\CMS\Core\Configuration\Loader\YamlFileLoader;
use TYPO3\CMS\Core\Configuration\SiteConfiguration;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\ExpressionLanguage\Resolver;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\Core\Settings\Category;
use TYPO3\CMS\Core\Settings\SettingDefinition;
use TYPO3\CMS\Core\Settings\SettingsTypeRegistry;
use TYPO3\CMS\Core\Site\Entity\Site;
use TYPO3\CMS\Core\Site\Entity\SiteSettings;
use TYPO3\CMS\Core\Site\Set\CategoryRegistry;
use TYPO3\CMS\Core\Site\Set\SetDefinition;
use TYPO3\CMS\Core\Site\Set\SetRegistry;
use TYPO3\CMS\Core\Site\SiteFinder;
use TYPO3\CMS\Core\Site\SiteSettingsFactory;
use TYPO3\CMS\Core\Tests\Functional\SiteHandling\SiteBasedTestTrait;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

/**
 * Records YAML loading, site sets, settings and site configuration results for the Rust port.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/site/oracle/SiteOracleTest.php
 */
final class SiteOracleTest extends FunctionalTestCase
{
    use SiteBasedTestTrait;

    protected const LANGUAGE_PRESETS = [
        'EN' => ['id' => 0, 'title' => 'English', 'locale' => 'en_US.UTF8'],
        'DE' => ['id' => 1, 'title' => 'German', 'locale' => 'de_DE.UTF8', 'iso' => 'de'],
    ];

    protected array $coreExtensionsToLoad = ['fluid_styled_content', 'felogin', 'form', 'seo', 'indexed_search', 'theme_camino', 'redirects'];
    protected array $testExtensionsToLoad = [
        'typo3/sysext/core/Tests/Functional/Fixtures/Extensions/test_sets',
        'typo3/sysext/core/Tests/Functional/Fixtures/Extensions/test_site_settings',
        'typo3/sysext/core/Tests/Functional/Fixtures/Extensions/test_set_labels_only',
        'typo3/sysext/frontend/Tests/Functional/Fixtures/Extensions/test_site_sets',
        'crates/site/oracle/Extensions/rust_oracle_site',
    ];

    private const LOADER_FIXTURES = 'EXT:core/Tests/Functional/Configuration/Loader/Fixtures/';
    private const OWN_FIXTURES = 'EXT:rust_oracle_site/Resources/Private/Yaml/';

    private static array $environment = [];
    private static array $yaml = [];
    private static array $loader = [];
    private static array $sets = [];
    private static array $sites = [];

    #[Test]
    public function recordYaml(): void
    {
        $root = rtrim(ORIGINAL_ROOT, '/');
        $files = [];
        $iterator = new \RecursiveIteratorIterator(new \RecursiveDirectoryIterator($root . '/typo3/sysext', \FilesystemIterator::SKIP_DOTS));
        foreach ($iterator as $file) {
            if (in_array($file->getExtension(), ['yaml', 'yml'], true)) {
                $files[] = [$file->getPathname(), [0]];
            }
        }
        foreach (glob(__DIR__ . '/Yaml/*.yaml') as $file) {
            $files[] = [$file, [0, Yaml::PARSE_OBJECT_FOR_MAP]];
        }
        usort($files, static fn(array $a, array $b): int => strcmp($a[0], $b[0]));
        foreach ($files as [$file, $flagsList]) {
            foreach ($flagsList as $flags) {
                $case = ['file' => $file, 'objectForMap' => $flags !== 0];
                try {
                    $case['result'] = self::value(Yaml::parse((string)file_get_contents($file), $flags));
                } catch (\Throwable $e) {
                    $case['error'] = $e::class . ': ' . $e->getMessage();
                }
                self::$yaml[] = $case;
            }
        }

        $cases = [];
        $upstream = ['Berta.yaml', 'InvalidYamlFiles/LoadEmptyYaml.yaml', 'InvalidYamlFiles/LoadInvalidYaml.yaml', 'LoadWithAnImport.yaml', 'LoadWithMultipleImports.yaml', 'LoadWithImportAndRelativeFiles.yaml', 'LoadWithPlaceholders.yaml', 'LoadWithGlobbedImports.yaml', 'LoadWithGlobbedImportsWithPathTraversal.yaml', 'NumericKeys/Base.yaml', 'Placeholder/Berta.yaml'];
        foreach ($upstream as $file) {
            foreach ([YamlFileLoader::PROCESS_PLACEHOLDERS | YamlFileLoader::PROCESS_IMPORTS, YamlFileLoader::PROCESS_IMPORTS, YamlFileLoader::PROCESS_PLACEHOLDERS | YamlFileLoader::PROCESS_IMPORTS | YamlFileLoader::RETHROW_IMPORT_EXCEPTIONS, 0] as $flags) {
                $cases[] = [self::LOADER_FIXTURES . $file, $flags, []];
            }
        }
        $cases[] = [self::LOADER_FIXTURES . 'LoadWithPlaceholdersInKeys.yaml', 3, ['env' => 'bestVersion', 'bar' => 'foo']];
        $cases[] = [self::LOADER_FIXTURES . 'LoadWihPlaceholdersInKeysResolvedKeyAlreadyExisting.yaml', 3, ['bar' => 'foo']];
        $cases[] = [self::LOADER_FIXTURES . 'LoadWithUnresolvablePlaceholdersInKeys.yaml', 3, ['env' => 'bestVersion', 'bar' => 'foo']];
        $cases[] = [self::LOADER_FIXTURES . 'LoadWithNestedPlaceholders.yaml', 3, ['foo' => '%firstset.myinitialversion%']];
        $cases[] = [self::LOADER_FIXTURES . 'Env/Berta.yaml', 3, ['foo' => 'barbaz']];
        $cases[] = [self::LOADER_FIXTURES . 'Env/Berta.yaml', 3, []];
        $cases[] = [self::LOADER_FIXTURES . 'Env/NullAndFalse.yaml', 3, [
            'optionFalse' => 'false', 'optionNull1' => '0', 'optionNull2' => '"0"', 'optionNull3' => '',
            'optionFilled' => 'barbaz', 'optionEmptyString1' => '""', 'optionEmptyString2' => "''",
        ]];
        $placeholderEnv = ['ORACLE_A' => 'alpha', 'ORACLE_EMPTY' => '', 'ORACLE_NESTED' => '%settings.domain%', 'ORACLE_KEY' => 'envKey', 'ORACLE_EXISTING' => 'existing', 'ORACLE_IMPORT' => 'Parts/first.yaml'];
        foreach (['Imports.yaml', 'GlobImport.yaml', 'Placeholders.yaml', 'PlaceholderNonScalar.yaml', 'PlaceholderEmptyName.yaml', 'PlaceholderKeyExists.yaml', 'PlaceholderKeyUnresolvable.yaml', 'PlaceholderKeyUnresolvableNull.yaml', 'ImportPlaceholder.yaml', 'ImportMissing.yaml', 'ImportOutside.yaml', 'ImportBroken.yaml', 'NotData.yaml', 'Empty.yaml', 'OnlyComments.yaml', 'DoesNotExist.yaml', '../Yaml/Parts/first.yaml'] as $file) {
            foreach ([3, 2, 11, 7, 15, 0] as $flags) {
                $cases[] = [self::OWN_FIXTURES . $file, $flags, $placeholderEnv];
            }
        }
        $cases[] = ['typo3conf/ext/rust_oracle_site/Resources/Private/Yaml/Imports.yaml', 3, []];
        $cases[] = ['/etc/hosts', 3, []];
        $cases[] = ['EXT:not_loaded/file.yaml', 3, []];
        foreach ($cases as [$file, $flags, $env]) {
            foreach ($env as $name => $value) {
                putenv($name . '=' . $value);
            }
            $case = ['file' => $file, 'flags' => $flags, 'env' => $env];
            try {
                $case['result'] = self::value((new YamlFileLoader(new NullLogger()))->load($file, $flags));
            } catch (\Throwable $e) {
                $case['error'] = self::exception($e);
            }
            foreach ($env as $name => $value) {
                putenv($name);
            }
            self::$loader[] = $case;
        }
        self::$environment = $this->environment();
        self::assertTrue(true);
    }

    #[Test]
    public function recordSets(): void
    {
        $registry = $this->get(SetRegistry::class);
        $all = [];
        foreach ($registry->getAllSets() as $key => $set) {
            $all[] = ['key' => (string)$key, ...self::set($set)];
        }
        $invalid = [];
        foreach ($registry->getInvalidSets() as $key => $error) {
            $invalid[] = ['key' => (string)$key, 'name' => $error['name'], 'error' => $error['error']->value, 'context' => $error['context']];
        }
        $queries = [];
        foreach (self::setQueries() as $names) {
            $queries[] = [
                'names' => $names,
                'result' => array_map(static fn(SetDefinition $set): string => $set->name, $registry->getSets(...$names)),
                'hasSet' => array_map(static fn(string $name): bool => $registry->hasSet($name), $names),
            ];
        }
        $categories = [];
        foreach (self::setQueries() as $names) {
            $case = ['names' => $names];
            try {
                $case['result'] = array_map(self::category(...), $this->get(CategoryRegistry::class)->getCategories(...$names));
            } catch (\Throwable $e) {
                $case['error'] = self::exception($e);
            }
            $categories[] = $case;
        }
        $settings = [];
        foreach (self::settingsCompositions() as $name => [$raw, $sets]) {
            $case = ['name' => $name, 'raw' => self::value($raw), 'sets' => $sets];
            try {
                $case += self::settings($this->get(SiteSettingsFactory::class)->composeSettings($raw, $sets));
            } catch (\Throwable $e) {
                $case['error'] = self::exception($e);
            }
            $settings[] = $case;
        }
        $types = [];
        $typeRegistry = $this->get(SettingsTypeRegistry::class);
        foreach (self::typeDefinitions() as [$type, $default, $options]) {
            $definition = new SettingDefinition(key: 'oracle.type', type: $type, default: $default, label: 'Type', options: $options);
            $settingsType = $typeRegistry->get($type);
            foreach (self::typeValues($type) as $value) {
                $valid = $settingsType->validate($value, $definition);
                $types[] = [
                    'type' => $type,
                    'default' => self::value($default),
                    'options' => self::value($options),
                    'value' => self::value($value),
                    'valid' => $valid,
                    'transformed' => $valid ? self::value($settingsType->transformValue($value, $definition)) : null,
                ];
            }
        }
        self::$sets = ['all' => $all, 'invalid' => $invalid, 'queries' => $queries, 'categories' => $categories, 'settings' => $settings, 'types' => $types];
        self::$environment = $this->environment();
        self::assertTrue(true);
    }

    private static function typeDefinitions(): array
    {
        return [
            ['string', '', []], ['string', 'abc', ['min' => 3]], ['string', 'abc', ['max' => 3]],
            ['text', '', []], ['text', 'abc', ['min' => 1, 'max' => 5]],
            ['int', 0, []], ['int', 5, ['min' => 0, 'max' => 100]], ['int', 6, ['min' => 1, 'step' => 5]],
            ['number', 0, []], ['number', 1.5, ['min' => -1.5, 'max' => 100, 'step' => 0.5]], ['number', 0.3, ['step' => 0.1]],
            ['bool', false, []], ['page', 0, []], ['stringlist', [], []], ['color', '#fff', []],
            ['url', '', []], ['url', 'https://typo3.org/', ['pattern' => '^https://']],
        ];
    }

    private static function typeValues(string $type): array
    {
        $scalars = [
            true, false, null, 0, 1, -10, 32425, PHP_INT_MAX, 1337, 0.0, -0.0, 13.37, 32.325, 0.1 + 0.2, 1e20, 2.5, 3.0,
            '', '0', '1', '32425', '-32425', '0032425', '+5', ' 5', '5 ', '32.325', '13.37', '1e3', '.5', '5.', '0.30',
            'true', 'false', 'on', 'off', 'yes', 'no', 'TRUE', '1337', 'null', 'foobar', 'multibyte äöü',
            '#0246ef', '#0246efcc', '#fff', '#0246EF', '#0246EFCC', '#FFF', 'rgb(10, 20,30)', 'rgb(10 20 30)', 'rgb(10 20 30 / 0.3)',
            'rgba(10, 20,30, 0.3)', '#0246eg', '#0246efcz', '#ff444', '#ff43', '#fi4', 'rgb(10, 257,30)', 'rgba(10, 20,30, 1.3)',
            '#<img', 'rgb( 1 , 2 , 3 )', 'rgba(1,2,3,.5)', 'rgba(1,2,3,1e-1)', 'rgb(1  2 3)', 'rgb(-0, 1, 2)', 'rgba(1,2,3,1)',
            'https://typo3.org/', 'http://example.com:8080/path?q=1#f', 'ftp://example.com', 'mailto:a@b.c', 'news:comp.lang',
            'file:///etc', '//example.com', 'https://exa_mple.com', 'https://user:pass@example.com', 'https://us er@example.com',
            'https://-bad.com', 'https://bad-.com', 'https://a..b', 'https://[::1]/', 'http://[fe80::1%25en0]/', 'https://bücher.de',
            'https://example.com.', 'https://x.' . str_repeat('a', 64) . '.com', 'HTTPS://EXAMPLE.COM', 'https://example.com/%zz',
            '["a","b"]', '{"a":"b"}', '[["a"]]', '[1,2.50,null,true]', '[]', 'not json', '"string"', '[1,', new \stdClass(),
        ];
        $arrays = [['foobar', 'null'], ['1337', -10, 13.37, 0, '0', PHP_INT_MAX], [true, false, 'true', 'false'], [1 => 'foo'], ['foo' => 'bar'], [], [null]];
        $stringish = in_array($type, ['string', 'text', 'color'], true);
        return $stringish ? $scalars : [...$scalars, ...$arrays];
    }

    private static function setQueries(): array
    {
        return [
            [],
            ['typo3tests/set-1'],
            ['typo3tests/set-1', 'typo3tests/set-5'],
            ['typo3tests/set-1', 'typo3tests/set-unavailable'],
            ['typo3tests/set-1-override'],
            ['typo3tests/circular-a'],
            ['typo3tests/set-enum-labels', 'typo3tests/set-labels-only'],
            ['typo3/theme-camino'],
            ['typo3/felogin', 'typo3/form', 'typo3/seo-sitemap', 'typo3/indexed-search', 'typo3/fluid-styled-content', 'typo3/redirects'],
            ['rust-oracle/child'],
            ['rust-oracle/order-f'],
            ['rust-oracle/order-e', 'rust-oracle/order-a'],
            ['rust-oracle/duplicate', 'rust-oracle/anchors', 'rust-oracle/labels', 'rust-oracle/custom-paths'],
            ['rust-oracle/route-enhancers', 'rust-oracle/optional-cycle-a', 'rust-oracle/missing'],
            ['typo3tests/site-settings-set-1', 'typo3tests/site-settings-map', 'typo3tests/site-settings-legacy-tree'],
            ['typo3tests/multi-site', 'typo3tests/site1', 'typo3tests/site2', 'typo3/email'],
        ];
    }

    /**
     * Inputs of SiteSettingsFactory::composeSettings(), partly from SiteSettingsTest.
     */
    private static function settingsCompositions(): array
    {
        $validationSet = ['typo3tests/site-settings-set-1'];
        return [
            'set-1 defaults' => [[], $validationSet],
            'set-1 valid overrides' => [[
                'example.string.with.min.option' => 'foobar', 'example.string.with.max.option' => 'fo', 'example.string.with.minmax.option' => 'bar',
                'example.int.with.min.option' => 4, 'example.int.with.max.option' => 2, 'example.int.with.step.option' => 2,
                'example.int.with.minmax.option' => 3, 'example.int.with.minmaxstep.option' => 7, 'example.number.with.min.option' => 3.4,
                'example.number.with.max.option' => 3.2, 'example.number.with.step.option' => 3.3, 'example.number.with.minmax.option' => 3.3,
                'example.number.with.minmaxstep.option' => 3.7,
            ], $validationSet],
            'set-1 invalid overrides' => [[
                'example.string.with.min.option' => 'fo', 'example.string.with.max.option' => 'foobar', 'example.string.with.minmax.option' => 'foobar',
                'example.int.with.min.option' => 2, 'example.int.with.max.option' => 4, 'example.int.with.step.option' => 8,
                'example.int.with.minmax.option' => 4, 'example.int.with.minmaxstep.option' => 4, 'example.number.with.min.option' => 3.2,
                'example.number.with.max.option' => 3.4, 'example.number.with.step.option' => 3.4, 'example.number.with.minmax.option' => 3.4,
                'example.number.with.minmaxstep.option' => 3.4,
            ], $validationSet],
            'invalid default set' => [[], ['typo3tests/site-settings-set-with-invalid-settings-default']],
            'invalid type set' => [[], ['typo3tests/site-settings-set-with-invalid-settings-type']],
            'map' => [[], ['typo3tests/site-settings-map']],
            'map with map override' => [['foo.bar' => 'override'], ['typo3tests/site-settings-map']],
            'map with tree override' => [['foo' => ['bar' => 'override']], ['typo3tests/site-settings-map']],
            'map with map and tree override' => [['foo.bar' => 'override2', 'foo' => ['bar' => 'override']], ['typo3tests/site-settings-map']],
            'legacy tree' => [[], ['typo3tests/site-settings-legacy-tree']],
            'legacy tree with map override' => [['foo.bar' => 'override'], ['typo3tests/site-settings-legacy-tree']],
            'legacy tree with tree override' => [['foo' => ['bar' => 'override']], ['typo3tests/site-settings-legacy-tree']],
            'legacy tree with map and tree override' => [['foo.bar' => 'override2', 'foo' => ['bar' => 'override']], ['typo3tests/site-settings-legacy-tree']],
            'no sets' => [['a' => ['b' => 1, 'c' => [true, null]], 'd.e' => 'x'], []],
            'no sets conflicting paths' => [['x' => 'scalar', 'x.y' => 'nested', 'z' => ['w' => 1], 'z.w.v' => 2, 'esc' => ['a.b' => 'dot']], []],
            'map overrides tree' => [['oracle' => ['int' => 3], 'oracle.int' => 4, 'oracle.string' => 'map'], ['rust-oracle/base']],
            'theme camino' => [['camino' => ['colorScheme' => 'theme-ocean-breeze', 'header' => ['fixedPosition' => 'yes']]], ['typo3/theme-camino']],
            'core sets' => [[], ['typo3/felogin', 'typo3/form', 'typo3/seo-sitemap', 'typo3/indexed-search', 'typo3/fluid-styled-content', 'typo3/redirects', 'typo3/email']],
            'oracle child' => [[], ['rust-oracle/child']],
            'oracle child coercions' => [[
                'oracle.int' => '9', 'oracle.intStep' => 5, 'oracle.number' => '1e1', 'oracle.numberInt' => 4.0,
                'oracle.bool' => 'no', 'oracle.boolOff' => 1, 'oracle.stringlist' => ['x', 2, false], 'oracle.color' => 'rgb(300,0,0)',
                'oracle.colorRgb' => '#abc', 'oracle.url' => 'https://valid.example/path?q=1', 'oracle.urlEmpty' => 'not a url',
                'oracle.page' => '-3', 'oracle.string' => true, 'oracle.text' => 12.5, 'child.flag' => 'true',
                'oracle' => ['enum' => 'two', 'tags' => 7, 'description' => false],
                'unknown' => ['deep' => ['er' => 1.0]],
            ], ['rust-oracle/child']],
            'oracle child invalid values' => [[
                'oracle.int' => 'abc', 'oracle.intStep' => 3, 'oracle.number' => '10.75', 'oracle.numberInt' => 'x',
                'oracle.boolOff' => 'maybe', 'oracle.stringlist' => '{"a": 1}', 'oracle.color' => '#ggg', 'oracle.colorRgb' => 'rgba(1,2,3,2)',
                'oracle.url' => 'ftp://example.com/', 'oracle.page' => '1.5', 'oracle.text' => new \stdClass(),
            ], ['rust-oracle/child']],
            'oracle anchors and labels' => [[], ['rust-oracle/anchors', 'rust-oracle/labels', 'rust-oracle/duplicate', 'rust-oracle/custom-paths']],
        ];
    }

    public static function siteScenarios(): \Generator
    {
        yield 'upstream invalid sites' => [['copy' => 'typo3/sysext/core/Tests/Functional/Configuration/Fixtures/InvalidSites', 'env' => ['TYPO3_TESTING_INVALID_SITES_EMPTY_HOST' => '']]];
        yield 'site writer' => [['writer' => true]];
        yield 'languages and base variants' => [['env' => ['ORACLE_DOMAIN' => 'oracle.example', 'ORACLE_NAME' => 'Rust'], 'files' => [
            'main/config.yaml' => <<<'YAML'
                rootPageId: 1
                base: 'https://%env(ORACLE_DOMAIN)%/'
                websiteTitle: 'Oracle %env(ORACLE_NAME)%'
                baseVariants:
                  - base: 'https://dev.example.com/'
                    condition: 'applicationContext == "Development"'
                  - base: 'https://testing.%env(ORACLE_DOMAIN)%:8443/'
                    condition: 'applicationContext == "Testing"'
                languages:
                  - languageId: 0
                    title: English
                    locale: en_US.UTF-8
                    base: /
                    flag: global
                    navigationTitle: ''
                    websiteTitle: 'English site'
                  - languageId: 1
                    title: Deutsch
                    locale: de_DE.UTF-8
                    base: de/
                    flag: de
                    fallbackType: fallback
                    fallbacks: '0'
                    hreflang: de-DE
                    navigationTitle: Deutsch (DE)
                  - languageId: 2
                    title: Français
                    locale: fr_CA
                    base: 'https://fr.example.com/'
                    fallbacks: '1,0'
                    enabled: false
                    typo3Language: fr
                  - languageId: 3
                    title: Serbian
                    locale: sr-Latn-RS
                    base: example.rs/sr/
                    flag: empty-empty
                    fallbacks: 1
                    baseVariants:
                      - base: 'https://sr.local/'
                        condition: 'syntax error ('
                      - base: '/sr-testing/'
                        condition: 'applicationContext matches "/^Test/"'
                  - languageId: 4
                    title: C locale
                    locale: C
                    base: '/c/'
                    enabled: 0
                    fallbacks: [0, '3']
                  - languageId: 5
                    title: No base
                    locale: 'de_DE@euro'
                    custom: { anything: [1, 2] }
                errorHandling:
                  - errorCode: 404
                    errorHandler: Page
                    errorContentSource: 't3://page?uid=404'
                  - errorCode: '500'
                    errorHandler: PHP
                    errorPhpClassFQCN: 'Vendor\Handler'
                YAML,
            'second/config.yaml' => <<<'YAML'
                rootPageId: '20'
                base: 'second.example.org/sub/'
                languages:
                  - languageId: 1
                    title: Only German
                    locale: de-AT
                    base: /
                  - languageId: 0
                    title: Late default
                    locale: en
                    base: en/
                YAML,
            'second/page.tsconfig' => "mod.web_layout.oracle = 1\n",
            'no-languages/config.yaml' => "rootPageId: 30\nbase: /\n",
            '123/config.yaml' => "rootPageId: 40\nbase: 'http://[::1]:8080/numeric/'\n",
        ]]];
        yield 'imports and placeholders' => [['env' => ['ORACLE_KEY' => 'fromEnv', 'ORACLE_PORT' => '8081'], 'files' => [
            'imported/config.yaml' => <<<'YAML'
                imports:
                  - { resource: 'EXT:rust_oracle_site/Resources/Private/Yaml/Parts/first.yaml' }
                  - { resource: 'shared/base.yaml' }
                base: 'http://imported.example:%env(ORACLE_PORT)%/'
                '%env(ORACLE_KEY)%': keyFromEnv
                pageTitle: 'Root %rootPageId%'
                settings:
                  fromConfig: '%env(ORACLE_KEY)%'
                YAML,
            'imported/shared/base.yaml' => "rootPageId: 2\nwebsiteTitle: Shared\nlist: [shared]\n",
        ]]];
        yield 'sets and settings' => [['env' => ['ORACLE_SETTING' => 'fromEnv'], 'files' => [
            'sets/config.yaml' => <<<'YAML'
                rootPageId: 3
                base: 'https://sets.example/'
                dependencies:
                  - rust-oracle/child
                  - typo3/seo-sitemap
                  - rust-oracle/route-enhancers
                  - rust-oracle/missing
                  - typo3tests/circular-a
                  - rust-oracle/invalid-default
                settings:
                  ignored: because settings.yaml exists
                routeEnhancers:
                  OracleEnhancer:
                    routePath: '/own/{param}'
                  Own:
                    type: Simple
                YAML,
            'sets/settings.yaml' => <<<'YAML'
                imports:
                  - { resource: 'more-settings.yaml' }
                oracle:
                  string: fromSite
                  int: '8'
                  number: 4
                oracle.bool: 'off'
                oracle.color: 'rgb(255 255 255)'
                oracle.page: abc
                fromEnv: '%env(ORACLE_SETTING)%'
                plugin.tx_seo.view.templateRootPath: 'EXT:oracle/Templates/'
                YAML,
            'sets/more-settings.yaml' => "imported:\n  setting: 1\noracle.text: imported\n",
            'sets/setup.typoscript' => "page = PAGE\npage.10 = TEXT\n",
            'sets/constants.typoscript' => "site.constant = 1\n",
            'sets/page.tsconfig' => "TCEFORM.pages.title.disabled = 1\n",
            'inline/config.yaml' => <<<'YAML'
                rootPageId: 4
                base: 'https://inline.example/'
                dependencies: [rust-oracle/base]
                settings:
                  oracle:
                    string: inline
                    int: 2
                  free: '%env(ORACLE_SETTING)%'
                YAML,
            'inline/constants.typoscript' => "only.constants = 1\n",
            'empty-settings/config.yaml' => "rootPageId: 5\nbase: /empty/\ndependencies: [typo3/theme-camino]\nsettings:\n  ignored: 1\n",
            'empty-settings/settings.yaml' => '',
            'theme/config.yaml' => "rootPageId: 6\nbase: /theme/\ndependencies: [typo3/theme-camino, typo3/fluid-styled-content]\nwebsiteTitle: Camino\n",
        ]]];
        $files = [];
        $bases = ['https://www.typo3.org', 'https://www.typo3.org/howdy', 'https://www.typo3.org/howdy/', 'www.typo3.org', 'www.typo3.org/partner', 'www.typo3.org/partner/', '/partner', '/partner/', 'partner/', '/partner/?id=nice-to-see-you', '/partner/?in-crime=nice-to-see-you', '', 'HTTPS://Upper.Example/Path/', 'https://example.com:443/', 'http://example.com:80/', 'wss://example.com:443/socket', 'https://example.com/%7Euser/a%2', 'https://example.com/?a=b=c&&d#x#y', 'https://xn--bcher-kva.example/'];
        foreach ($bases as $index => $base) {
            $files['base-' . $index . '/config.yaml'] = Yaml::dump(['rootPageId' => 200 + $index, 'base' => $base]);
        }
        $languageBases = [['https://www.typo3.org', 'en'], ['https://www.typo3.org', 'us/en'], ['https://www.typo3.com/microsites/', '/onboarding/'], ['https://www.typo3.com/microsites/', 'onboarding/'], ['https://www.typo3.org', 'https://www.typo3.it'], ['blabla.car', 'www.typo3.fr'], ['/', '?x=1'], ['https://www.typo3.org/', '//cdn.example/x']];
        foreach ($languageBases as $index => [$base, $languageBase]) {
            $files['language-base-' . $index . '/config.yaml'] = Yaml::dump(['rootPageId' => 300 + $index, 'base' => $base, 'languages' => [['languageId' => 0, 'base' => $languageBase, 'locale' => 'it_IT.UTF-8']]], 4);
        }
        $languages = [];
        foreach (['', '0', '1,2', [0], ['1', '2'], [1, 2], 2, true] as $index => $fallbacks) {
            $languages[] = ['languageId' => $index + 1, 'base' => '/l' . $index . '/', 'locale' => 'fr', 'fallbacks' => $fallbacks];
        }
        foreach ([['de', null], ['en_US.UTF-8', 'default'], ['en_US.UTF-8', null], ['C', null], ['de_AT.UTF-8', 'de_AT'], ['de_AT.UTF-8', null], ['de_AT.UTF-8', 'de'], ['default', null], ['zh-Hant-TW', null], ['', null]] as $index => [$locale, $typo3Language]) {
            $languages[] = array_filter(['languageId' => $index + 20, 'base' => '/t' . $index . '/', 'locale' => $locale, 'typo3Language' => $typo3Language, 'navigationTitle' => 'NavTitle', 'customValue' => 'a custom value'], static fn($value): bool => $value !== null);
        }
        $files['language-options/config.yaml'] = Yaml::dump(['rootPageId' => 400, 'base' => '/', 'languages' => $languages], 4);
        yield 'upstream entity cases' => [['files' => $files]];
        yield 'invalid configurations' => [['env' => ['ORACLE_LIST' => 'x'], 'files' => [
            'unsupported-scheme/config.yaml' => "rootPageId: 100\nbase: 'ftp://example.com/'\n",
            'port-zero/config.yaml' => "rootPageId: 101\nbase: 'https://example.com:0/'\n",
            'port-too-large/config.yaml' => "rootPageId: 102\nbase: 'https://example.com:70000/'\n",
            'space-host/config.yaml' => "rootPageId: 103\nbase: 'https://exa mple.com/'\n",
            'integer-base/config.yaml' => "rootPageId: 104\nbase: 123\n",
            'root-page-zero/config.yaml' => "rootPageId: 0\nbase: /\n",
            'unresolvable-key/config.yaml' => "rootPageId: 105\n'%env(ORACLE_UNSET)%': x\n",
            'non-scalar-placeholder/config.yaml' => "rootPageId: 106\nlist: [a]\ntitle: 'x %list%'\n",
            'import-missing/config.yaml' => "imports:\n  - { resource: 'missing.yaml' }\nrootPageId: 107\n",
            'import-broken/config.yaml' => "imports:\n  - { resource: 'broken.yaml' }\nrootPageId: 108\n",
            'import-broken/broken.yaml' => "a: [b\n",
            'broken-settings/config.yaml' => "rootPageId: 109\nbase: /\n",
            'broken-settings/settings.yaml' => "a: 'unterminated\n",
            'missing-locale/config.yaml' => "rootPageId: 110\nbase: /\nlanguages:\n  - languageId: 0\n    base: /\n  - languageId: 1\n    base: /de/\n    locale: 5\n",
            'language-locale-int/config.yaml' => "rootPageId: 111\nbase: /\nlanguages:\n  - languageId: 0\n    base: /\n    locale: 5\n",
            'idn/config.yaml' => "rootPageId: 112\nbase: 'https://bücher.example/'\n",
            'userinfo/config.yaml' => "rootPageId: 113\nbase: 'https://user:secret@example.com/path with space/?q=a b&x#frag ment'\n",
            'relative-path/config.yaml' => "rootPageId: 114\nbase: 'sub/path'\nlanguages:\n  - languageId: 0\n    locale: en_GB\n    base: 'nested'\n",
            'language-base-variant-invalid/config.yaml' => "rootPageId: 115\nbase: 'https://ok.example/'\nlanguages:\n  - languageId: 0\n    locale: en\n    base: /\n    baseVariants:\n      - base: 'https://'\n        condition: 'true'\n",
            'duplicate-root/config.yaml' => "rootPageId: 116\nbase: /dup-a/\n",
            'duplicate-root-2/config.yaml' => "rootPageId: 116\nbase: /dup-b/\n",
            'csp/config.yaml' => "rootPageId: 117\nbase: /csp/\n",
            'csp/csp.yaml' => "inheritDefault: true\nmutations:\n  - mode: extend\n    directive: img-src\n    sources: ['https://*.example.com']\n",
            'dependencies-string/config.yaml' => "rootPageId: 118\nbase: /deps/\ndependencies:\n  - rust-oracle/base\nbaseVariants: []\n",
            '.hidden/config.yaml' => "rootPageId: 119\nbase: /hidden/\n",
            'no-config/settings.yaml' => "a: 1\n",
        ]]];
    }

    #[DataProvider('siteScenarios')]
    #[Test]
    public function recordSites(array $scenario): void
    {
        $sitesPath = Environment::getConfigPath() . '/sites';
        GeneralUtility::rmdir($sitesPath, true);
        GeneralUtility::mkdir_deep($sitesPath);
        if (isset($scenario['copy'])) {
            foreach (glob(ORIGINAL_ROOT . $scenario['copy'] . '/*/*') as $file) {
                $target = $sitesPath . '/' . basename(dirname($file)) . '/' . basename($file);
                GeneralUtility::mkdir_deep(dirname($target));
                copy($file, $target);
            }
        }
        if ($scenario['writer'] ?? false) {
            $this->writeSiteConfiguration(
                'writer',
                $this->buildSiteConfiguration(7, 'https://writer.example/'),
                [$this->buildDefaultLanguageConfiguration('EN', '/'), $this->buildLanguageConfiguration('DE', '/de/', ['EN'])],
                $this->buildErrorHandlingConfiguration('Fluid', [404]),
                ['rust-oracle/child', 'typo3/felogin'],
            );
        }
        foreach ($scenario['files'] ?? [] as $file => $content) {
            GeneralUtility::mkdir_deep(dirname($sitesPath . '/' . $file));
            file_put_contents($sitesPath . '/' . $file, $content);
        }
        $env = $scenario['env'] ?? [];
        foreach ($env as $name => $value) {
            putenv($name . '=' . $value);
        }
        try {
            $result = ['env' => $env, 'files' => $this->siteFiles($sitesPath), 'conditions' => $this->conditions($sitesPath)];
            try {
                ['sites' => $sites, 'invalidSites' => $invalidSites] = $this->get(SiteConfiguration::class)->getSitesForValidation();
                $result['sites'] = array_values(array_map(fn(Site $site): array => $this->site($site), $sites));
                $result['invalidSites'] = array_values($invalidSites);
                $result['lookups'] = $this->lookups($sites, $invalidSites);
            } catch (\Throwable $e) {
                $result['error'] = self::exception($e);
            }
        } finally {
            foreach ($env as $name => $value) {
                putenv($name);
            }
        }
        self::$sites[$this->dataName()] = $result;
        self::$environment = $this->environment();
        self::assertTrue(true);
    }

    public static function tearDownAfterClass(): void
    {
        parent::tearDownAfterClass();
        self::write('yaml-oracle.json', ['yaml' => self::$yaml, 'loader' => self::$loader], 0);
        self::write('site-oracle.json', ['sets' => self::$sets, 'sites' => self::$sites], JSON_PRETTY_PRINT);
    }

    private static function write(string $file, array $data, int $flags): void
    {
        $json = json_encode(
            ['environment' => self::$environment, ...$data],
            $flags | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR
        );
        $root = rtrim(ORIGINAL_ROOT, '/');
        $json = str_replace([Environment::getProjectPath(), $root], ['/instance', '/repository'], $json);
        file_put_contents(__DIR__ . '/../tests/fixtures/' . $file, $json . "\n");
    }

    private function siteFiles(string $sitesPath): array
    {
        $files = [];
        $iterator = new \RecursiveIteratorIterator(new \RecursiveDirectoryIterator($sitesPath, \FilesystemIterator::SKIP_DOTS));
        foreach ($iterator as $file) {
            $files[substr($file->getPathname(), strlen($sitesPath) + 1)] = (string)file_get_contents($file->getPathname());
        }
        ksort($files);
        return $files;
    }

    /**
     * SiteFinder lookups by identifier, root page id and root line (page 1000 + root page id
     * below the root page).
     */
    private function lookups(array $sites, array $invalidSites): array
    {
        $this->get(CacheManager::class)->getCache('runtime')->flush();
        $this->get(CacheManager::class)->getCache('core')->flush();
        $finder = $this->get(SiteFinder::class);
        $rootPageIds = [...array_map(static fn(Site $site): int => $site->getRootPageId(), $sites), ...array_column($invalidSites, 'rootPageId'), 9999];
        $rootPageIds = array_values(array_unique(array_filter($rootPageIds, static fn(?int $id): bool => $id !== null)));
        $identifiers = [...array_map('strval', array_keys($sites)), ...array_map('strval', array_keys($invalidSites)), 'unknown'];
        $lookup = static function (callable $find): array {
            try {
                return ['site' => $find()->getIdentifier()];
            } catch (\Throwable $e) {
                return ['error' => self::exception($e)];
            }
        };
        $lookups = [];
        foreach ($identifiers as $identifier) {
            $lookups[] = ['identifier' => $identifier, ...$lookup(static fn() => $finder->getSiteByIdentifier($identifier))];
        }
        foreach ($rootPageIds as $id) {
            $lookups[] = ['rootPageId' => $id, ...$lookup(static fn() => $finder->getSiteByRootPageId($id))];
            $lookups[] = ['pageId' => 1000 + $id, 'rootLine' => [1000 + $id, $id], ...$lookup(static fn() => $finder->getSiteByPageId(1000 + $id, [['uid' => 1000 + $id], ['uid' => $id]]))];
        }
        $lookups[] = ['pageId' => 0, 'rootLine' => [], ...$lookup(static fn() => $finder->getSiteByPageId(0, []))];
        return $lookups;
    }

    /**
     * Verdicts of all base variant conditions, as Site evaluates them.
     */
    private function conditions(string $sitesPath): array
    {
        $conditions = [];
        foreach (glob($sitesPath . '/*/config.yaml') as $file) {
            try {
                $configuration = (new YamlFileLoader(new NullLogger()))->load($file);
            } catch (\Throwable) {
                continue;
            }
            $variants = is_array($configuration['baseVariants'] ?? null) ? $configuration['baseVariants'] : [];
            foreach ((array)($configuration['languages'] ?? []) as $language) {
                if (is_array($language['baseVariants'] ?? null)) {
                    $variants = [...$variants, ...$language['baseVariants']];
                }
            }
            foreach ($variants as $variant) {
                $condition = (string)($variant['condition'] ?? '');
                try {
                    $verdict = (bool)GeneralUtility::makeInstance(Resolver::class, 'site', [])->evaluate($condition);
                } catch (SyntaxError) {
                    $verdict = 'syntax-error';
                } catch (\Throwable $e) {
                    $verdict = self::exception($e);
                }
                $conditions[] = [$condition, $verdict];
            }
        }
        return $conditions;
    }

    private function site(Site $site): array
    {
        $languages = [];
        foreach ($site->getAllLanguages() as $id => $language) {
            $languages[] = [
                'id' => $id,
                'array' => self::value($language->toArray()),
                'base' => self::uri($language->getBase()),
                'localeName' => $language->getLocale()->getName(),
                'script' => $language->getLocale()->getLanguageScriptCode(),
                'country' => $language->getLocale()->getCountryCode(),
            ];
        }
        $invalidSets = [];
        foreach ($site->invalidSets as $key => $error) {
            $invalidSets[] = ['key' => (string)$key, 'name' => $error['name'], 'error' => $error['error']->value, 'context' => $error['context']];
        }
        $registry = $this->get(SetRegistry::class);
        $typoScriptSets = [];
        foreach ($registry->getSets(...$site->getSets()) as $set) {
            $typoScriptSets[] = ['name' => $set->name, 'typoscript' => $set->typoscript];
        }
        $flat = [];
        foreach ($site->getSettings()->getAllFlat() as $name => $value) {
            $flat[] = [(string)$name, (string)$value];
        }
        return [
            'identifier' => $site->getIdentifier(),
            'rootPageId' => $site->getRootPageId(),
            'base' => self::uri($site->getBase()),
            'configuration' => self::value($site->getConfiguration()),
            'rawConfiguration' => self::value($site->getRawConfiguration()),
            'sets' => $site->getSets(),
            'invalidSets' => $invalidSets,
            'settings' => self::settings($site->getSettings()),
            'typoscript' => $site->getTypoScript() === null ? null : ['setup' => $site->getTypoScript()->setup, 'constants' => $site->getTypoScript()->constants],
            'tsconfig' => $site->getTSconfig()?->pageTSconfig,
            'isTypoScriptRoot' => $site->isTypoScriptRoot(),
            'defaultLanguage' => $site->getDefaultLanguage()->getLanguageId(),
            'enabledLanguages' => array_keys($site->getLanguages()),
            'languages' => $languages,
            'typoscriptSite' => [
                'identifier' => $site->getIdentifier(),
                'websiteTitle' => $site->getConfiguration()['websiteTitle'] ?? '',
                'isTypoScriptRoot' => $site->isTypoScriptRoot(),
                'sets' => $typoScriptSets,
                'settings' => $flat,
                'constants' => $site->getTypoScript()?->constants,
                'setup' => $site->getTypoScript()?->setup,
            ],
        ];
    }

    private static function uri(\Psr\Http\Message\UriInterface $uri): array
    {
        return [
            'string' => (string)$uri,
            'scheme' => $uri->getScheme(),
            'userInfo' => $uri->getUserInfo(),
            'host' => $uri->getHost(),
            'port' => $uri->getPort(),
            'path' => $uri->getPath(),
            'query' => $uri->getQuery(),
            'fragment' => $uri->getFragment(),
        ];
    }

    private static function settings(SiteSettings $settings): array
    {
        return [
            'identifiers' => $settings->getIdentifiers(),
            'map' => self::value($settings->getMap()),
            'tree' => self::value($settings->getAll()),
            'flat' => self::value($settings->getAllFlat()),
            'isEmpty' => $settings->isEmpty(),
        ];
    }

    private static function set(SetDefinition $set): array
    {
        return [
            'name' => $set->name,
            'label' => $set->label,
            'dependencies' => self::value($set->dependencies),
            'optionalDependencies' => self::value($set->optionalDependencies),
            'settingsDefinitions' => array_map(self::definition(...), $set->settingsDefinitions),
            'categoryDefinitions' => array_map(static fn($category): array => [
                'key' => $category->key,
                'label' => $category->label,
                'description' => $category->description,
                'icon' => $category->icon,
                'parent' => $category->parent,
            ], $set->categoryDefinitions),
            'typoscript' => $set->typoscript,
            'pagets' => $set->pagets,
            'settings' => self::value($set->settings),
            'hidden' => $set->hidden,
            'routeEnhancers' => self::value($set->routeEnhancers),
        ];
    }

    private static function definition(SettingDefinition $definition): array
    {
        return [
            'key' => $definition->key,
            'type' => $definition->type,
            'default' => self::value($definition->default),
            'label' => $definition->label,
            'description' => $definition->description,
            'readonly' => $definition->readonly,
            'enum' => self::value($definition->enum),
            'category' => $definition->category,
            'tags' => self::value($definition->tags),
            'options' => self::value($definition->options),
        ];
    }

    private static function category(Category $category): array
    {
        return [
            'key' => $category->key,
            'label' => $category->label,
            'description' => $category->description,
            'icon' => $category->icon,
            'settings' => array_map(static fn(SettingDefinition $definition): string => $definition->key, $category->settings),
            'categories' => array_map(self::category(...), $category->categories),
        ];
    }

    private static function exception(\Throwable $e): array
    {
        return ['class' => $e::class, 'code' => $e->getCode(), 'message' => $e->getMessage()];
    }

    /**
     * PHP values with their types: arrays as [key, value] pairs, floats and objects wrapped.
     */
    private static function value(mixed $value): mixed
    {
        return match (true) {
            is_array($value) => self::pairs($value),
            is_float($value) => ['float' => var_export($value, true)],
            $value instanceof \stdClass => ['object' => self::pairs((array)$value)],
            is_object($value) => ['class' => $value::class],
            default => $value,
        };
    }

    private static function pairs(array $array): array
    {
        $pairs = [];
        foreach ($array as $key => $value) {
            $pairs[] = [$key, self::value($value)];
        }
        return $pairs;
    }

    private function environment(): array
    {
        $packages = [];
        foreach ($this->get(PackageManager::class)->getActivePackages() as $package) {
            $packages[] = [
                'key' => $package->getPackageKey(),
                'composerName' => $package->getValueFromComposerManifest('name'),
                'path' => $package->getPackagePath(),
                'realPath' => realpath($package->getPackagePath()) . '/',
            ];
        }
        return [
            'projectPath' => Environment::getProjectPath(),
            'publicPath' => Environment::getPublicPath(),
            'sitesPath' => Environment::getConfigPath() . '/sites',
            'packages' => $packages,
        ];
    }
}
