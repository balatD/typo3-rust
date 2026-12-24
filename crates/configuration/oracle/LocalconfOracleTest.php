<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Configuration;

use PHPUnit\Framework\Attributes\Test;
use TYPO3\CMS\Core\Cache\Frontend\PhpFrontend;
use TYPO3\CMS\Core\Configuration\ConfigurationManager;
use TYPO3\CMS\Core\Configuration\Extension\ExtLocalconfFactory;
use TYPO3\CMS\Core\Configuration\ExtensionConfiguration;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\Core\Utility\ExtensionManagementUtility;
use TYPO3\CMS\Core\Utility\GeneralUtility;

require_once __DIR__ . '/AbstractExtensionSetsTestCase.php';

/**
 * Records `TYPO3_CONF_VARS` and `T3_SERVICES` after `ext_localconf.php` for the sets of
 * TcaOracleTest, and for settings of the instance in `settings.php` and `additional.php`.
 *
 * Usage: Build/Scripts/rustFunctionalOracle.sh crates/configuration/oracle/LocalconfOracleTest.php
 */
final class LocalconfOracleTest extends AbstractExtensionSetsTestCase
{
    private const TARGET = __DIR__ . '/../tests/fixtures/localconf.json';

    /** Globals `ext_localconf.php` changes; TYPO3_USER_SETTINGS is always the same */
    private const GLOBALS = ['TYPO3_CONF_VARS', 'T3_SERVICES', 'TYPO3_USER_SETTINGS'];

    private array $parts = [];

    /**
     * Settings of the instance, the code of additional.php and what replaces it in YAML.
     */
    private static function instances(): array
    {
        $settings = [
            'BE' => ['debug' => true, 'installToolPassword' => 'x', 'loginRateLimit' => '3'],
            'DB' => ['Connections' => ['Default' => ['driver' => 'mysqli', 'port' => 3306, 'password' => 'secret', 'tableoptions' => ['charset' => 'utf8mb4']]]],
            'EXTCONF' => ['adminpanel' => ['modules' => 'replaced'], 'lang' => ['availableLanguages' => ['de']]],
            'EXTENSIONS' => ['backend' => ['loginLogo' => 'EXT:x/logo.svg', 'own' => ['a' => 1]], 'gone' => ['x' => 'y'], 'scheduler' => ['maxLifetime' => '__UNSET']],
            'FE' => ['defaultTypoScript_setup' => 'page = PAGE', 'defaultTypoScript_constants.' => ['siteSets' => '0'], 'contentRenderingTemplates' => ['own']],
            'GFX' => ['processor_stripColorProfileParameters' => ['-strip'], 'jpg_quality' => 90],
            'RTE' => ['Presets' => ['default' => 'EXT:my/Default.yaml', 'minimal' => '', 'full' => 0]],
            'SYS' => ['caching' => ['cacheConfigurations' => ['dashboard_rss' => ['backend' => 'own'], 'extensionmanager_ter_api' => false, 'pages' => ['options' => ['compression' => '__UNSET']]]], 'livesearch' => null, 'phpTimeZone' => 'Europe/Berlin'],
            'NEW' => [3 => 'three', 'a' => 1.5],
            'T3_SERVICES' => ['auth' => [\TYPO3\CMS\Core\Authentication\AuthenticationService::class => ['priority' => 99, 'own' => true, 'os' => 'win', 'subtype' => 'changed']]],
        ];
        $synchronized = ['extensionmanager' => ['offlineMode' => 0, 'automaticInstallation' => true]];
        return [
            'settings' => ['settings' => $settings],
            // Every value ext_localconf.php only sets when there is none
            'own values' => ['settings' => [
                'DB' => ['Connections' => ['Default' => ['driverMiddlewares' => ['own' => ['target' => 'x']]]]],
                'RTE' => ['Presets' => array_fill_keys(['sys_news', 'form-label', 'form-content', 'default', 'minimal', 'full'], 'EXT:my/Own.yaml')],
                'SYS' => ['caching' => ['cacheConfigurations' => ['dashboard_rss' => ['backend' => 'own'], 'extensionmanager_ter_api' => ['backend' => 'own']]]],
            ]],
            'other types' => ['settings' => [
                'DB' => ['Connections' => ['Default' => ['driverMiddlewares' => false]]],
                'RTE' => ['Presets' => array_fill_keys(['sys_news', 'form-label', 'form-content', 'default', 'minimal', 'full'], '0')],
                'SYS' => ['caching' => ['cacheConfigurations' => ['dashboard_rss' => 'own', 'extensionmanager_ter_api' => 1]]],
            ]],
            'additional' => [
                'settings' => ['SYS' => ['sitename' => 'Settings', 'trustedHostsPattern' => '.*']],
                'php' => <<<'PHP'
                    $GLOBALS['TYPO3_CONF_VARS']['SYS']['sitename'] .= ' & more';
                    $GLOBALS['TYPO3_CONF_VARS']['DB']['Connections']['Default']['password'] = getenv('DB_PASSWORD');
                    $GLOBALS['TYPO3_CONF_VARS']['DB']['Connections']['Default']['host'] = getenv('DB_HOST') ?: 'localhost';
                    if (getenv('IS_DDEV_PROJECT')) {
                        $GLOBALS['TYPO3_CONF_VARS'] = array_replace_recursive($GLOBALS['TYPO3_CONF_VARS'], [
                            'MAIL' => ['transport' => 'smtp', 'transport_smtp_server' => 'localhost:1025'],
                            'SYS' => ['devIPmask' => '*'],
                        ]);
                    }
                    if (getenv('OTHER')) {
                        $GLOBALS['TYPO3_CONF_VARS']['SYS']['devIPmask'] = 'no';
                    }
                    $GLOBALS['TYPO3_CONF_VARS']['EXTENSIONS']['backend']['backendLogo'] = 'EXT:x/additional.svg';
                    unset($GLOBALS['TYPO3_CONF_VARS']['FE']['eID_include'], $GLOBALS['TYPO3_CONF_VARS']['SYS']['features']['redirects.hitCount']);
                    $GLOBALS['TYPO3_CONF_VARS']['SC_OPTIONS']['t3lib/class.t3lib_tcemain.php']['processDatamapClass'][] = 'First';
                    PHP,
                'yaml' => <<<'YAML'
                    - concat: {path: [SYS, sitename], value: ' & more'}
                    - set: {path: [DB, Connections, Default, password], value: {$get: {env: DB_PASSWORD}}}
                    - set: {path: [DB, Connections, Default, host], value: {$get: {env: DB_HOST, default: localhost}}}
                    - when: {enabled: {env: IS_DDEV_PROJECT}}
                      merge:
                        path: []
                        value:
                          MAIL: {transport: smtp, transport_smtp_server: 'localhost:1025'}
                          SYS: {devIPmask: '*'}
                    - when: {enabled: {env: OTHER}}
                      set: {path: [SYS, devIPmask], value: 'no'}
                    - set: {path: [EXTENSIONS, backend, backendLogo], value: 'EXT:x/additional.svg'}
                    - unset: {path: [FE, eID_include]}
                    - unset: {path: [SYS, features, redirects.hitCount]}
                    - append: {path: [SC_OPTIONS, t3lib/class.t3lib_tcemain.php, processDatamapClass], value: First}
                    YAML,
            ],
            // Equal apart from order and types, so they stay as they are
            'extension configuration' => [
                'extensions' => ['core', 'extensionmanager'],
                'settings' => ['EXTENSIONS' => $synchronized],
            ],
            'extension configuration of an extension without template' => [
                'extensions' => ['core', 'extensionmanager'],
                'settings' => ['EXTENSIONS' => $synchronized + ['core' => ['x' => 1]]],
            ],
        ];
    }

    #[Test]
    public function record(): void
    {
        ini_set('serialize_precision', '-1');
        $directory = dirname((new ConfigurationManager())->getSystemConfigurationFileLocation());
        $bootstrapped = $GLOBALS['TYPO3_CONF_VARS'];
        $original = require $directory . '/settings.php';
        // Written, and sorted, after the bootstrap has filled them
        unset($original['EXTENSIONS']);

        $sets = $this->sets();
        $instances = [];
        foreach ($sets as $name => $set) {
            $instances[$name] = ['extensions' => $set[0], 'settings' => $set[1] ?? []];
        }
        $env = ['DB_PASSWORD' => 'from the environment', 'IS_DDEV_PROJECT' => 'true', 'OTHER' => '0'];
        foreach ($env as $name => $value) {
            putenv($name . '=' . $value);
        }

        // What the bootstrap of a real instance computed
        $real = $this->load($directory, $sets['all'][0], $original, '');
        // From ext_tables.php of the styleguide
        unset($bootstrapped['BE']['customPermOptions']['tx_styleguide_custom']);
        self::assertSame($bootstrapped, $real['TYPO3_CONF_VARS']);

        $recorded = [];
        foreach ($instances + self::instances() as $name => $instance) {
            $keys = $instance['extensions'] ?? $sets['all'][0];
            $globals = $this->load($directory, $keys, $instance['settings'], $instance['php'] ?? '');
            $recorded[$name] = [
                'packages' => $keys,
                'settings' => (object)$instance['settings'],
                'additional' => $instance['yaml'] ?? null,
                'conf' => array_map($this->store(...), $globals['TYPO3_CONF_VARS']),
                'services' => $this->store($globals['T3_SERVICES']),
            ];
        }
        file_put_contents(self::TARGET, json_encode([
            'env' => $env,
            'instances' => $recorded,
            'parts' => $this->parts,
        ], JSON_THROW_ON_ERROR | JSON_PRESERVE_ZERO_FRACTION | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE) . "\n");
    }

    /**
     * The steps of `Bootstrap::init()`, with the extension configuration as the install tool and the
     * first access write it.
     */
    private function load(string $directory, array $keys, array $settings, string $additional): array
    {
        file_put_contents($directory . '/settings.php', '<?php return ' . var_export($settings, true) . ';');
        file_put_contents($directory . '/additional.php', '<?php ' . $additional);
        $packageManager = $this->packageManager($keys);
        $original = $this->get(PackageManager::class);
        ExtensionManagementUtility::setPackageManager($packageManager);
        GeneralUtility::setSingletonInstance(PackageManager::class, $packageManager);
        unset($GLOBALS['T3_SERVICES'], $GLOBALS['TYPO3_USER_SETTINGS']);
        $before = array_diff_key($GLOBALS, array_flip(self::GLOBALS));
        try {
            (new ConfigurationManager())->exportConfiguration();
            (new ExtensionConfiguration())->synchronizeExtConfTemplateWithLocalConfigurationOfAllExtensions(true);
            (new ExtLocalconfFactory($packageManager, $this->createStub(PhpFrontend::class)))->loadUncached();
        } finally {
            ExtensionManagementUtility::setPackageManager($original);
            GeneralUtility::removeSingletonInstance(PackageManager::class, $packageManager);
        }
        self::assertSame($before, array_diff_key($GLOBALS, array_flip(self::GLOBALS)));
        if (in_array('backend', $keys, true)) {
            self::assertSame(['columns' => [], 'showitem' => ''], $GLOBALS['TYPO3_USER_SETTINGS']);
        }
        return ['TYPO3_CONF_VARS' => $GLOBALS['TYPO3_CONF_VARS'], 'T3_SERVICES' => $GLOBALS['T3_SERVICES'] ?? []];
    }

    /**
     * Most parts are the same in many sets and only written once.
     */
    private function store(mixed $part): string
    {
        $hash = substr(md5(serialize($part)), 0, 12);
        $this->parts[$hash] = $part;
        return $hash;
    }
}
