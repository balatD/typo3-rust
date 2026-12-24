<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

use TYPO3\CMS\Backend\Configuration\SiteTcaConfiguration;
use TYPO3\CMS\Core\Cache\CacheManager;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Utility\GeneralUtility;

require_once __DIR__ . '/BackendModulesOracleTest.php';

/**
 * Records the "Sites" module: overview, details, forms, saving and deleting of site
 * configurations, the inline rows of the form and the settings editor, with the files below
 * `typo3conf/sites` after every request, and frontend requests that see the changed sites.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/SiteConfigurationOracleTest.php
 */
final class SiteConfigurationOracleTest extends BackendModulesOracleTest
{
    protected const FIXTURE = 'site-configuration.json';

    private const ENV = [
        'RUST_ORACLE_HOST' => 'env.example.com',
        'RUST_ORACLE_PATH' => 'from-env',
        'RUST_ORACLE_ROOT' => '22',
        'RUST_ORACLE_LOCALE' => 'nl_NL.UTF-8',
    ];

    /**
     * Files a scenario starts with besides the shared ones, `null` removes a file.
     */
    private const SITE_FILES = [
        'duplicates' => [
            'twin/config.yaml' => "rootPageId: 1\nbase: 'http://localhost/'\nlanguages:\n  - { title: English, languageId: 0, base: /, locale: en_US.UTF-8, flag: gb }\n  - { title: Danish, languageId: 7, base: /de/, locale: da_DK.UTF-8, flag: dk }\n",
        ],
        'empty' => [
            'main/config.yaml' => null, 'imported/config.yaml' => null, 'placeholder/config.yaml' => null,
            'unassigned/config.yaml' => null, 'invalid/config.yaml' => null, 'broken/config.yaml' => null, 'noroot/config.yaml' => null,
        ],
    ];

    private const READ_ONLY_FILES = ['main/config.yaml', 'main/settings.yaml'];

    protected array $testExtensionsToLoad = [
        'crates/site/oracle/Extensions/rust_oracle_site',
        'crates/backend/oracle/SiteFixtures/Extensions/rust_oracle_site_module',
    ];

    protected function setUp(): void
    {
        foreach (self::ENV as $name => $value) {
            putenv($name . '=' . $value);
        }
        parent::setUp();
        $sites = $this->sitesPath();
        GeneralUtility::rmdir($sites, true);
        $source = __DIR__ . '/SiteFixtures/sites';
        $files = [];
        foreach (new \RecursiveIteratorIterator(new \RecursiveDirectoryIterator($source, \FilesystemIterator::SKIP_DOTS)) as $file) {
            $files[substr($file->getPathname(), strlen($source) + 1)] = file_get_contents($file->getPathname());
        }
        foreach (self::SITE_FILES as $scenario => $changes) {
            if (str_contains((string)$this->dataName(), $scenario)) {
                $files = array_replace($files, $changes);
            }
        }
        foreach (array_filter($files, is_string(...)) as $path => $content) {
            GeneralUtility::mkdir_deep(dirname($sites . '/' . $path));
            file_put_contents($sites . '/' . $path, $content);
        }
        $connection = $this->get(ConnectionPool::class)->getConnectionForTable('pages');
        $page = ['pid' => 0, 'doktype' => 1, 'is_siteroot' => 1, 'perms_userid' => 1, 'perms_groupid' => 1, 'perms_user' => 31, 'perms_group' => 27];
        foreach ([
            20 => ['title' => 'Imported & <shared>', 'slug' => '/'],
            21 => ['title' => 'Invalid', 'slug' => '/'],
            22 => ['title' => 'Placeholder', 'slug' => '/'],
            23 => ['title' => 'Without site', 'slug' => '/'],
            24 => ['title' => 'Nested root', 'slug' => '/nested', 'pid' => 4],
            25 => ['title' => 'Folder', 'slug' => '/', 'doktype' => 254, 'is_siteroot' => 0],
            26 => ['title' => 'Hidden root', 'slug' => '/', 'hidden' => 1, 'is_siteroot' => 0],
            27 => ['title' => 'Deleted root', 'slug' => '/', 'deleted' => 1],
        ] as $uid => $row) {
            $connection->insert('pages', ['uid' => $uid, 'sorting' => $uid * 256] + $row + $page);
        }
        // The TypoScript of the site renders the frontend, the root template would clear it
        $connection->delete('sys_template', ['pid' => 1]);
        if (str_contains((string)$this->dataName(), 'with the module')) {
            $connection->executeStatement("UPDATE be_groups SET groupMods = groupMods || ',site,site_configuration'");
        }
        if (str_contains((string)$this->dataName(), 'read-only')) {
            foreach (self::READ_ONLY_FILES as $file) {
                chmod($sites . '/' . $file, 0444);
            }
        }
        $this->get(CacheManager::class)->flushCaches();
    }

    protected function tearDown(): void
    {
        foreach (self::ENV as $name => $value) {
            putenv($name);
        }
        parent::tearDown();
    }

    /**
     * Responses that are only read for their tokens are recorded without their body.
     */
    public static function tearDownAfterClass(): void
    {
        parent::tearDownAfterClass();
        $file = __DIR__ . '/../tests/fixtures/' . self::FIXTURE;
        $recording = json_decode(file_get_contents($file));
        foreach ($recording->scenarios as $scenario) {
            foreach ($scenario->steps as $step) {
                if (!$step->request->compare) {
                    $step->response->body = '';
                }
            }
        }
        file_put_contents($file, json_encode($recording, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRESERVE_ZERO_FRACTION) . "\n");
    }

    private function sitesPath(): string
    {
        return $this->instancePath . '/typo3conf/sites';
    }

    protected function environment(): array
    {
        // the site of the inherited scenarios
        GeneralUtility::mkdir_deep($this->sitesPath() . '/modules');
        file_put_contents($this->sitesPath() . '/modules/config.yaml', '');
        $environment = parent::environment();
        $environment['sites'] = new \stdClass();
        $environment['env'] = self::ENV;
        $environment['readOnlySiteFiles'] = ['admin read-only' => self::READ_ONLY_FILES];
        $environment['siteTca'] = $this->get(SiteTcaConfiguration::class)->getTca();
        return $environment;
    }

    protected function observedTables(): array
    {
        clearstatcache();
        $files = [];
        foreach (new \RecursiveIteratorIterator(new \RecursiveDirectoryIterator($this->sitesPath(), \FilesystemIterator::SKIP_DOTS)) as $file) {
            $files[substr($file->getPathname(), strlen($this->sitesPath()) + 1)] = file_get_contents($file->getPathname());
        }
        ksort($files, SORT_STRING);
        return parent::observedTables() + ['siteFiles' => $files];
    }

    /**
     * `{context:<object group>}` is the signed configuration of an inline field in the latest
     * form, `{wrongContext:…}` the same with another signature, `{tamperedContext:…}` with another
     * configuration, `{formToken}` the token of the latest settings editor.
     */
    protected function resolvePlaceholders(mixed $value, array $bodies): mixed
    {
        if (is_string($value) && preg_match('/^\{(context|wrongContext|tamperedContext):([^}]+)\}$/', $value, $placeholder)) {
            $pattern = '/"' . preg_quote($placeholder[2], '/') . '":\{(?:"min"|"top"):.*?"context":(\{"config":"(?:[^"\\\\]|\\\\.)*","hmac":"[0-9a-f]+"\})/';
            foreach (array_reverse($bodies) as $body) {
                if (!preg_match($pattern, $body, $matches)) {
                    continue;
                }
                $context = json_decode($matches[1], true);
                if ($placeholder[1] === 'wrongContext') {
                    $context['hmac'] = str_repeat('0', 40);
                } elseif ($placeholder[1] === 'tamperedContext') {
                    $context['config'] = '{"tampered":true,' . substr($context['config'], 1);
                }
                return (string)json_encode($context, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE);
            }
            return '';
        }
        if (is_string($value) && preg_match('#^https://localhost/(?!typo3)#', $value)) {
            // The cache knows only the identifier of the site and keeps the constants it had before a
            // change of its sets or settings
            $this->get(CacheManager::class)->getCache('typoscript')->flush();
        }
        if ($value === '{formToken}') {
            foreach (array_reverse($bodies) as $body) {
                if (preg_match('/&quot;formToken&quot;:&quot;([0-9a-f]+)/', $body, $matches)) {
                    return $matches[1];
                }
            }
            return '';
        }
        return parent::resolvePlaceholders($value, $bodies);
    }

    public static function scenarios(): \Generator
    {
        $https = 'https://localhost';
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
        $path = '/typo3/module/site/configuration';
        $module = static fn(string $route = '', string $query = '', ?array $body = null, string $token = ''): array => [
            $body === null ? 'GET' : 'POST',
            $https . $path . $route . '?token=' . ($token ?: '{token:' . $path . $route . '}') . ($query !== '' ? '&' . $query : ''),
            ['headers' => ['Referer' => $https . '/typo3/main']] + ($body !== null ? ['body' => $body] : []),
        ];
        // The tokens of the routes are in the links of these pages, which other scenarios compare
        $quiet = static fn(array $step): array => array_replace_recursive($step, [2 => ['compare' => false]]);
        $links = [$quiet($module()), $quiet($module('/edit', 'site=main')), $quiet($module('/editSettings', 'site=main'))];
        $frontend = static fn(string $uri): array => ['GET', $https . $uri, []];

        yield 'admin views' => [[
            ...$start('admin'),
            $module(),
            $module('', 'viewMode=list'),
            $module(),
            $module('', 'viewMode=unknown'),
            $module('/detail', 'site=main'),
            $module('/detail', 'site=imported&returnUrl=/typo3/main'),
            $module('/detail', 'site=placeholder&returnUrl=https://example.com/'),
            $module('/detail', 'site=unassigned'),
            $module('/detail', 'site=invalid'),
            $module('/detail', 'site=broken'),
            $module('/detail', 'site=unknown'),
            $module('/detail'),
        ]];
        yield 'admin forms' => [[
            ...$start('admin'),
            $module(),
            $module('/edit', 'site=main'),
            $module('/edit', 'site=imported&returnUrl=/typo3/main'),
            $module('/edit', 'site=placeholder'),
            $module('/edit', 'site=invalid'),
            $module('/edit', 'site=unassigned'),
            $module('/edit', 'pageUid=23'),
            $module('/edit', 'pageUid=9999'),
            $module('/edit', 'site=broken'),
            $module('/edit', 'site=noroot'),
            $module('/edit', 'site=unknown'),
            $module('/edit'),
        ]];
        yield 'admin settings' => [[
            ...$start('admin'),
            $module(),
            $module('/editSettings', 'site=main'),
            $module('/editSettings', 'site=main&settingsMode=advanced&returnUrl=/typo3/main'),
            $module('/editSettings', 'site=imported&returnUrl=https://example.com/'),
            $module('/editSettings', 'site=unassigned&settingsMode=wrong'),
            $module('/editSettings', 'site=invalid'),
            $module('/editSettings', 'site=unknown'),
            $module('/editSettings'),
        ]];
        yield 'admin duplicates' => [[
            ...$start('admin'),
            $module(),
            $module('', 'viewMode=list'),
            $module('/edit', 'site=twin'),
        ]];
        yield 'admin empty' => [[
            ...$start('admin'),
            $module(),
            $module('/edit', 'pageUid=1'),
        ]];
        yield 'admin hidden sets' => [[
            ...$start('admin'),
            $module(),
            $module('/edit', 'site=main'),
        ], ['admin' => "options.sites.hideSets = rust-oracle/route, rust-oracle/order-a, rust-oracle/invalid-scalar"]];

        // The inline rows of the form
        $inline = static fn(string $action, array $arguments, string $group, string $kind = 'context'): array => [
            'POST',
            $https . '/typo3/ajax/siteconfiguration/inline/' . $action . '?token={token:/typo3/ajax/siteconfiguration/inline/' . $action . '}',
            ['body' => ['ajax' => $arguments + ['context' => '{' . $kind . ':data-0-site-' . $group . '}']]],
        ];
        $language = '1-languages-site_language';
        yield 'admin inline' => [[
            ...$start('admin'),
            $quiet($module()),
            $quiet($module('/edit', 'site=main')),
            $inline('create', ['data-0-site-' . $language], $language),
            $inline('create', ['data-0-site-' . $language, '5'], $language),
            $inline('create', ['data-0-site-' . $language, '0'], $language),
            $inline('create', ['data-0-site-' . $language, '', 'ar-SA'], $language),
            $inline('create', ['data-0-site-' . $language, '', 'xx-XX'], $language),
            $inline('create', ['data-0-site-' . $language, '4711'], $language),
            $inline('create', ['data-0-site-1-errorHandling-site_errorhandling'], '1-errorHandling-site_errorhandling'),
            $inline('create', ['data-0-site-1-routes-site_route'], '1-routes-site_route'),
            $inline('create', ['data-0-site-1-baseVariants-site_base_variant'], '1-baseVariants-site_base_variant'),
            ...array_map(static fn(int $uid): array => $inline('details', ['data-0-site-' . $language . '-' . $uid], $language), [0, 1, 2]),
            ...array_map(static fn(int $uid): array => $inline('details', ['data-0-site-1-errorHandling-site_errorhandling-' . $uid], '1-errorHandling-site_errorhandling'), [0, 1, 2, 3]),
            ...array_map(static fn(int $uid): array => $inline('details', ['data-0-site-1-routes-site_route-' . $uid], '1-routes-site_route'), [0, 1, 2]),
            $inline('details', ['data-0-site-1-baseVariants-site_base_variant-1'], '1-baseVariants-site_base_variant'),
            $inline('create', ['data-0-site-' . $language], $language, 'wrongContext'),
            $inline('create', ['data-0-site-' . $language], $language, 'tamperedContext'),
            $inline('details', ['data-0-site-' . $language . '-1'], $language, 'wrongContext'),
            $inline('details', ['data-0-site-' . $language . '-1'], $language, 'tamperedContext'),
            array_replace_recursive($inline('create', ['data-0-site-' . $language], $language), [2 => ['body' => ['ajax' => ['context' => '']]]]),
            array_replace_recursive($inline('create', ['data-0-site-' . $language], $language), [2 => ['body' => ['ajax' => ['context' => '{}']]]]),
            $quiet($module('/edit', 'site=invalid')),
            $inline('details', ['data-0-site-21-languages-site_language-1'], '21-languages-site_language'),
            $inline('create', ['data-0-site-21-languages-site_language', '1'], '21-languages-site_language'),
            $quiet($module('/edit', 'site=placeholder')),
            $inline('details', ['data-0-site-%env(RUST_ORACLE_ROOT)%-languages-site_language-0'], '%env(RUST_ORACLE_ROOT)%-languages-site_language'),
            $inline('create', ['data-0-site-%env(RUST_ORACLE_ROOT)%-routes-site_route'], '%env(RUST_ORACLE_ROOT)%-routes-site_route'),
        ]];

        // Saving
        $save = static fn(array $site, array $children = [], array $more = [], string $id = '1'): array => $module(
            '/save',
            '',
            $more + ['_savedok' => '1', 'closeDoc' => '0', 'rootPageId' => $id, 'returnUrl' => ''] + ['data' => ['site' => [$id => $site]] + $children]
        );
        $collapsed = [
            'identifier' => 'main',
            'websiteTitle' => 'Main: "the" site',
            'base' => '/',
            'baseVariants' => '0,1',
            'dependencies' => 'rust-oracle/child,rust-oracle/labels,rust-oracle/route',
            'languages' => '0,1,2',
            'errorHandling' => '0,1,2,3',
            'routes' => '0,1,2',
        ];
        $row = static fn(string $id, string $title, array $more = []): array => $more + [
            'languageId' => $id, 'title' => $title, 'enabled' => '1', 'locale' => 'en_US.UTF-8', 'hreflang' => '', 'base' => '/',
            'websiteTitle' => '', 'navigationTitle' => $title, 'fallbackType' => 'strict', 'fallbacks' => '', 'flag' => 'us',
        ];
        $placeholder = (string)PHP_INT_MAX;
        yield 'admin save' => [[
            ...$start('admin'),
            ...$links,
            $frontend('/'),
            // a disabled language, for users who may see it
            $frontend('/fr/traduit'),
            // nothing changed, the file is normalized
            $save($collapsed),
            $module('/edit', 'site=main'),
            $save($collapsed, [], ['returnUrl' => '/typo3/main?a=b&c=d']),
            // changed, added, removed and sorted rows
            $save(
                ['websiteTitle' => " It's # new\u{e9} ", 'base' => ' /new/ ', 'languages' => '0,1,NEW1,NEW2', 'errorHandling' => '1,NEW3', 'routes' => '2,NEW4,0', 'baseVariants' => 'NEW5'] + $collapsed,
                [
                    'site_language' => [
                        '1' => $row('1', 'German', ['pid' => '0', 'base' => '/ger/', 'locale' => 'de_AT.UTF-8', 'fallbackType' => 'fallback', 'fallbacks' => '0,2', 'enabled' => '0']),
                        'NEW1' => $row($placeholder, 'Added', ['pid' => '0', 'base' => '/added/']),
                        'NEW2' => $row('5', 'Español', ['pid' => '0', 'base' => '/es/', 'hreflang' => 'null', 'websiteTitle' => '12', 'navigationTitle' => '2024-01-01']),
                    ],
                    'site_errorhandling' => ['NEW3' => ['pid' => '0', 'errorCode' => '503', 'errorHandler' => 'PHP', 'errorPhpClassFQCN' => 'A\\B']],
                    'site_route' => ['NEW4' => ['pid' => '0', 'route' => 'security.txt', 'type' => 'staticText', 'content' => "Contact: x\r\n\r\n\tTab\u{a0}and \"quotes\" 'too' \\"]],
                    'site_base_variant' => ['NEW5' => ['pid' => '0', 'base' => 'https://x.example.com/', 'condition' => 'applicationContext == "Production"']],
                ]
            ),
            $frontend('/'),
            $frontend('/new/'),
            $frontend('/new/added/'),
            $frontend('/new/ger/'),
            $module(),
            $module('/edit', 'site=main'),
            // an array for a value that was none
            $save(['baseVariants' => '', 'errorHandling' => ''] + $collapsed, ['site_language' => ['1' => $row('1', 'German', ['fallbacks' => ['0', '2']])]]),
            $save(['baseVariants' => '', 'errorHandling' => '', 'languages' => '0,1,2,3'] + $collapsed, ['site_language' => ['3' => $row('5', 'Fallbacks', ['fallbacks' => ['0', '2']])]]),
            $frontend('/'),
            // everything that may be empty is
            $save(['identifier' => 'main', 'websiteTitle' => '', 'base' => '/', 'baseVariants' => '', 'dependencies' => '', 'languages' => '0', 'errorHandling' => '', 'routes' => '']),
            $module('/detail', 'site=main'),
            $frontend('/'),
            $frontend('/new/'),
            // the fields of the form an extension adds
            $save(['identifier' => 'main', 'base' => '/', 'languages' => '0', 'oracleCheck' => '1', 'oracleSelect' => '1', 'oracleNumber' => '1', 'oracleInt' => '12abc', 'oracleText' => "a\nb"]),
            $save(['identifier' => 'main', 'base' => '/', 'languages' => '0', 'oracleCheck' => '0', 'oracleSelect' => 'text', 'oracleNumber' => '99', 'oracleInt' => '', 'oracleText' => '']),
            $save(['identifier' => 'main', 'base' => '/', 'languages' => '0', 'oracleSelect' => ['1', 'text'], 'oracleNumber' => '5', 'dependencies' => ['rust-oracle/child', 'rust-oracle/route']]),
            $module('/edit', 'site=main'),
        ]];
        yield 'admin save imports and placeholders' => [[
            ...$start('admin'),
            ...$links,
            $save(['identifier' => 'imported', 'websiteTitle' => 'Shared title', 'base' => 'https://%env(RUST_ORACLE_HOST)%/imported/', 'dependencies' => 'rust-oracle/not-installed,rust-oracle/invalid-category', 'languages' => '0,1', 'errorHandling' => '', 'routes' => ''], [], [], '20'),
            $save(['identifier' => 'imported', 'websiteTitle' => 'Own title', 'base' => 'https://%env(RUST_ORACLE_HOST)%/changed/', 'dependencies' => 'rust-oracle/base', 'languages' => '1,0', 'errorHandling' => '', 'routes' => ''], ['site_language' => ['0' => $row('5', 'Espanol', ['base' => '/es/'])]], [], '20'),
            $save(['identifier' => 'imported', 'websiteTitle' => 'Own title', 'base' => 'https://%env(RUST_ORACLE_HOST)%/changed/', 'dependencies' => 'rust-oracle/base', 'languages' => '0,1', 'errorHandling' => '', 'routes' => ''], ['site_language' => ['0' => $row('5', 'Espanol', ['base' => '/es/'])]], [], '20'),
            $module('/edit', 'site=imported'),
            $save(['identifier' => 'placeholder', 'websiteTitle' => 'With a title', 'base' => 'https://%env(RUST_ORACLE_HOST)%/%env("RUST_ORACLE_PATH")%/', 'dependencies' => '', 'languages' => '0', 'errorHandling' => '', 'routes' => '0'], [], ['rootPageId' => '22'], '%env(RUST_ORACLE_ROOT)%'),
            $module('/edit', 'site=placeholder'),
            // placeholders that were not in the file
            $save(['identifier' => 'placeholder', 'websiteTitle' => '%env(DB_PASSWORD)%', 'base' => 'https://%env(RUST_ORACLE_HOST)%/', 'languages' => '0'], [], [], '22'),
            $save(['base' => '/%env(RUST_ORACLE_PATH)%/%other%/'] + $collapsed),
            $save(['websiteTitle' => '%custom.zeta%'] + $collapsed),
            $save(['identifier' => 'new', 'base' => '/%env(RUST_ORACLE_PATH)%/', 'languages' => 'NEW1'], ['site_language' => ['NEW1' => $row('0', 'English')]], ['rootPageId' => '23'], 'NEW9'),
            $module('/edit', 'site=main'),
        ]];
        yield 'admin new sites' => [[
            ...$start('admin'),
            ...$links,
            $module('/edit', 'pageUid=23'),
            $save(['identifier' => '../../Neue Site_1/ü', 'websiteTitle' => 'New', 'base' => 'https://new.example.com', 'dependencies' => 'rust-oracle/route', 'languages' => 'NEW1', 'errorHandling' => '', 'routes' => '', 'baseVariants' => ''], ['site_language' => ['NEW1' => $row($placeholder, 'English', ['pid' => '0'])]], ['rootPageId' => '23'], 'NEW9'),
            $module(),
            $module('/edit', 'site=neuesite_1'),
            $module('/editSettings', 'site=neuesite_1'),
            // identifiers in use, of a site and of an invalid one
            $save(['identifier' => 'main', 'base' => '/x/', 'languages' => 'NEW1'], ['site_language' => ['NEW1' => $row('0', 'English')]], ['rootPageId' => '24'], 'NEW9'),
            $save(['identifier' => 'broken', 'base' => '/y/', 'languages' => 'NEW1,NEW2'], ['site_language' => ['NEW1' => $row('0', 'English'), 'NEW2' => $row($placeholder, 'Second')]], ['rootPageId' => '26'], 'NEW9'),
            // a root page that has a site already
            $save(['identifier' => 'second', 'base' => '/z/', 'languages' => 'NEW1'], ['site_language' => ['NEW1' => $row('0', 'English')]], ['rootPageId' => '1'], 'NEW9'),
            $module(),
            // without a character that may be in an identifier, and in a folder without configuration
            $save(['identifier' => "\u{fc}/..", 'base' => '/empty/', 'languages' => 'NEW1'], ['site_language' => ['NEW1' => $row('0', 'English')]], ['rootPageId' => '25'], 'NEW9'),
            $save(['identifier' => '_shared', 'base' => '/%env(RUST_ORACLE_PATH)%/', 'languages' => 'NEW1'], ['site_language' => ['NEW1' => $row('0', 'English')]], ['rootPageId' => '25'], 'NEW9'),
            $save(['identifier' => 'nowhere', 'base' => '/z/', 'languages' => 'NEW1'], ['site_language' => ['NEW1' => $row('0', 'English')]], ['rootPageId' => '0'], 'NEW9'),
        ]];
        yield 'admin rename' => [[
            ...$start('admin'),
            ...$links,
            $save(['identifier' => 'Renamed Main'] + $collapsed),
            $module('/edit', 'site=renamedmain'),
            $frontend('/'),
            // the name of another site
            $save(['identifier' => 'unassigned', 'websiteTitle' => 'Still renamed'] + $collapsed),
            $module(),
            // the invalid site gets a valid language and another name
            $save(['identifier' => 'valid', 'base' => 'https://invalid.example.com/', 'languages' => '0,1,NEW1', 'routes' => '0'], ['site_language' => ['1' => $row('1', 'German', ['base' => '/de/']), 'NEW1' => $row($placeholder, 'French', ['base' => '/fr/'])]], ['_savedok' => '', '_saveandclosedok' => '1'], '21'),
            $module(),
        ]];
        yield 'admin refused' => [[
            ...$start('admin'),
            ...$links,
            $save(['base' => '//https:example.com/'] + $collapsed),
            $module(),
            $save(['base' => 'htttp://example.com/', 'baseVariants' => 'NEW1,NEW2'] + $collapsed, ['site_base_variant' => ['NEW1' => ['base' => '//https:x/', 'condition' => 'true'], 'NEW2' => ['base' => 'https://ok.example.com:99999/', 'condition' => '']]]),
            $save(['languages' => '0,NEW1'] + $collapsed, ['site_language' => ['NEW1' => $row('8', 'Port', ['base' => 'https://example.com:99999/'])]]),
            $module('/edit', 'site=main'),
            // required and duplicates
            $save(['base' => ''] + $collapsed),
            $save(['base' => '0'] + $collapsed),
            $save(['identifier' => ''] + $collapsed),
            $save(['identifier' => '../..'] + $collapsed),
            $save(['languages' => ''] + $collapsed),
            $save(['languages' => '0,9'] + $collapsed),
            $save(['routes' => '0,9'] + $collapsed),
            $save(['languages' => 'NEW1'] + $collapsed, ['site_language' => ['NEW1' => ['title' => 'Without id']]]),
            $save(['errorHandling' => 'NEW1'] + $collapsed, ['site_errorhandling' => ['NEW1' => ['errorHandler' => 'PHP']]]),
            $save(['oracleEval' => 'x'] + $collapsed),
            $save(['oracleGroup' => '1'] + $collapsed),
            $save(['unknownField' => '1'] + $collapsed),
            $save(['languages' => '0,1,NEW1', 'errorHandling' => '0,1,NEW2'] + $collapsed, [
                'site_language' => ['NEW1' => $row('1', 'Twice')],
                'site_errorhandling' => ['NEW2' => ['errorCode' => '404', 'errorHandler' => 'PHP', 'errorPhpClassFQCN' => 'X']],
            ]),
            $module(),
            // buttons and data
            $save(['websiteTitle' => 'Closed'] + $collapsed, [], ['closeDoc' => '1', 'returnUrl' => '/typo3/main']),
            $save(['websiteTitle' => 'Closed'] + $collapsed, [], ['closeDoc' => '1', 'returnUrl' => 'https://example.com/']),
            $save($collapsed, [], ['_savedok' => '']),
            $module('/save', '', ['_savedok' => '1']),
            $module('/save', '', ['_savedok' => '1', 'data' => ['site' => 'x']]),
            // tokens and methods
            $module('/save'),
            $module('/save', '', ['_savedok' => '1', 'data' => ['site' => ['1' => ['websiteTitle' => 'Forged'] + $collapsed]]], str_repeat('0', 64)),
            $module('/delete', '', ['site' => 'main'], str_repeat('0', 64)),
            $module('/saveSettings', 'site=main', ['CMD' => 'save'], str_repeat('0', 64)),
            $module('/dumpSettings', 'site=main', [], str_repeat('0', 64)),
            $module('/edit', 'site=main', null, str_repeat('0', 64)),
            $module('/delete', 'site=main'),
            $module('/saveSettings', 'site=main'),
            $module('/dumpSettings', 'site=main'),
        ]];
        yield 'admin read-only' => [[
            ...$start('admin'),
            ...$links,
            $save(['websiteTitle' => 'Not writable'] + $collapsed),
            $module(),
            $module('/saveSettings', 'site=main', ['formToken' => '{formToken}', 'CMD' => 'save', 'settings' => ['oracle.string' => 'x'], 'returnUrl' => '/typo3/main']),
            $module('/editSettings', 'site=main'),
        ]];
        yield 'admin delete' => [[
            ...$start('admin'),
            ...$links,
            $module('/delete', '', ['site' => 'unassigned']),
            $module(),
            $module('/delete', '', ['site' => 'broken']),
            $module('/delete', '', ['site' => 'unknown']),
            $module('/delete', '', ['site' => '']),
            $module('/delete', '', []),
            $frontend('/'),
            $module('/delete', '', ['site' => 'main']),
            $frontend('/'),
            $module(),
        ]];

        // The settings editor
        $settings = static fn(array $values, array $more = [], string $site = 'main'): array => $module('/saveSettings', 'site=' . $site, $more + ['formToken' => '{formToken}', 'CMD' => 'save', 'settings' => $values]);
        $dump = static fn(array $values, array $more = [], string $site = 'main'): array => $module('/dumpSettings', 'site=' . $site, $more + ['settings' => $values]);
        yield 'admin save settings' => [[
            ...$start('admin'),
            ...$links,
            $settings(['oracle.string' => 'from the site', 'oracle.int' => '9']),
            $settings([
                'oracle.string' => "It's: new", 'oracle.text' => "a\nb", 'oracle.int' => '3', 'oracle.intStep' => '6', 'oracle.number' => '7.5', 'oracle.numberInt' => '12',
                'oracle.boolOff' => '1', 'oracle.stringlist' => ['one', 'two: 2', ''], 'oracle.color' => '#00ff00', 'oracle.url' => 'https://example.com/', 'oracle.page' => '12',
                'oracle.enum' => '3', 'oracle.enumList' => '2', 'labels.derived' => 'b', 'child.flag' => '0',
            ]),
            $module('/editSettings', 'site=main'),
            $frontend('/'),
            // values that are not valid, read-only or the defaults
            $settings([
                'oracle.string' => 'redefined by child', 'oracle.int' => '99', 'oracle.intStep' => 'x', 'oracle.number' => 'abc', 'oracle.bool' => '0', 'oracle.boolOff' => 'maybe',
                'oracle.stringlist' => 'text', 'oracle.color' => 'nocolor<script>', 'oracle.url' => 'http://example.com/', 'oracle.page' => '-1', 'oracle.enum' => 'four', 'labels.explicit' => '5',
            ], ['CMD' => 'saveclose', 'returnUrl' => '/typo3/main']),
            $module('/editSettings', 'site=main&settingsMode=advanced'),
            $settings(['oracle.string' => 'x'], ['CMD' => 'saveclose']),
            $settings(['oracle.string' => 'y'], ['CMD' => 'close', 'returnUrl' => '/typo3/main']),
            $settings(['oracle.string' => 'y'], ['CMD' => 'close']),
            $settings(['oracle.string' => 'y'], ['CMD' => 'close', 'returnUrl' => 'https://example.com/']),
            $settings(['oracle.bool' => '0']),
            $settings(['not.defined' => 'y']),
            $settings(['oracle.string' => 'y'], ['formToken' => 'wrong']),
            $settings(['oracle.string' => 'y'], ['formToken' => '']),
            $settings(['oracle.string' => 'y'], [], 'unknown'),
            $settings(['oracle.string' => 'y'], [], '../sites/main'),
            // a site without file, with settings in its configuration
            $module('/editSettings', 'site=imported'),
            $settings([], [], 'imported'),
            $settings([], [], 'unassigned'),
            $dump([]),
            $dump(['oracle.string' => 'dumped', 'oracle.int' => '9', 'oracle.stringlist' => ['a']]),
            $dump(['oracle.string' => 'dumped', 'oracle.int' => '9'], ['specificSetting' => 'oracle.string']),
            $dump(['oracle.string' => 'redefined by child', 'oracle.int' => '9'], ['specificSetting' => 'oracle.none']),
            $dump(['not.defined' => 'y']),
            $dump([], [], 'unknown'),
            $module('/dumpSettings', '', []),
            $module('/saveSettings', '', []),
            $module('/detail', 'site=main'),
        ]];
        yield 'admin settings to defaults' => [[
            ...$start('admin'),
            ...$links,
            $save(['dependencies' => 'rust-oracle/base'] + $collapsed),
            $quiet($module('/editSettings', 'site=main')),
            $frontend('/'),
            $settings(['oracle.string' => 'fromBaseSet', 'oracle.int' => '7']),
            $frontend('/'),
            $module('/editSettings', 'site=main'),
        ]];

        foreach (['editor', 'editor with the module'] as $name) {
            // The access is refused before the token is checked, no page has a token for these routes
            $steps = array_map(static fn(array $step): array => array_replace($step, [1 => preg_replace('/\{token:[^}]+\}/', str_repeat('0', 64), $step[1])]), [
                $module(), $module('/detail', 'site=main'), $module('/edit', 'site=main'), $save(['websiteTitle' => 'By the editor'] + $collapsed),
                $module('/delete', '', ['site' => 'main']), $module('/editSettings', 'site=main'), $settings(['oracle.string' => 'editor']), $dump([]),
                $inline('create', ['data-0-site-' . $language], $language), $inline('details', ['data-0-site-' . $language . '-0'], $language),
            ]);
            yield $name => [[...$start('editor'), ...$steps, $module('', 'id=1'), $module('', 'id=9999'), $frontend('/fr/traduit')]];
        }
        yield 'nobody' => [[
            ['GET', $https . $path, []],
            ['POST', $https . $path . '/save', ['body' => ['_savedok' => '1', 'data' => ['site' => ['1' => $collapsed]]]]],
            ['POST', $https . $path . '/delete', ['body' => ['site' => 'main']]],
            ['POST', $https . '/typo3/ajax/siteconfiguration/inline/create', ['body' => ['ajax' => ['data-0-site-' . $language, 'context' => '{}']]]],
            $frontend('/fr/traduit'),
        ]];
    }
}
