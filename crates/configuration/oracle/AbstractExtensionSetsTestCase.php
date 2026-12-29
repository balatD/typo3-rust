<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Configuration;

use Psr\EventDispatcher\EventDispatcherInterface;
use TYPO3\CMS\Core\Cache\Frontend\PhpFrontend;
use TYPO3\CMS\Core\Configuration\ConfigurationManager;
use TYPO3\CMS\Core\Configuration\Extension\ExtLocalconfFactory;
use TYPO3\CMS\Core\Configuration\ExtensionConfiguration;
use TYPO3\CMS\Core\Configuration\Tca\TcaFactory;
use TYPO3\CMS\Core\EventDispatcher\ListenerProvider;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\Core\Utility\ExtensionManagementUtility;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\TestingFramework\Core\Functional\FunctionalTestCase;

/**
 * The sets of system extensions whose configuration is recorded: each one alone with its
 * requirements, all together, those of the demo instances, and all with other settings.
 */
abstract class AbstractExtensionSetsTestCase extends FunctionalTestCase
{
    /** Globals `ext_localconf.php` changes; TYPO3_USER_SETTINGS is always the same */
    private const GLOBALS = ['TYPO3_CONF_VARS', 'T3_SERVICES', 'TYPO3_USER_SETTINGS'];

    protected array $parts = [];

    protected array $coreExtensionsToLoad = [
        'adminpanel', 'belog', 'beuser', 'dashboard', 'extensionmanager', 'felogin', 'filelist', 'filemetadata',
        'fluid_styled_content', 'form', 'impexp', 'indexed_search', 'info', 'install', 'linkvalidator', 'lowlevel', 'opendocs',
        'reactions', 'recycler', 'redirects', 'reports', 'rte_ckeditor', 'scheduler', 'seo', 'styleguide', 'sys_note',
        'theme_camino', 'tstemplate', 'viewpage', 'webhooks', 'workspaces',
    ];

    /**
     * The active packages without those of the testing framework.
     */
    protected function packages(): array
    {
        return array_diff_key($this->get(PackageManager::class)->getActivePackages(), ['json_response' => true, 'private_container' => true]);
    }

    /**
     * @return array<string, array> Extension keys, settings and time zone by name
     */
    protected function sets(): array
    {
        $minimal = ['core', 'backend', 'frontend', 'extbase', 'fluid'];
        $demo = ['fluid_styled_content', 'felogin', 'rte_ckeditor', 'filelist', 'info', 'belog', 'beuser', 'tstemplate', 'viewpage'];
        $camino = ['impexp', 'theme_camino', 'rte_ckeditor', 'filelist', 'filemetadata', 'info', 'belog', 'beuser', 'tstemplate', 'viewpage'];
        $all = array_keys($this->packages());
        $sets = [];
        foreach ($all as $key) {
            $sets[$key] = [$this->withRequirements([$key])];
        }
        // These name fewer requirements than they have
        foreach (['extbase', 'fluid', 'install', 'indexed_search', 'felogin', 'styleguide', 'theme_camino'] as $key) {
            $sets[$key . ' with frontend'] = [$this->withRequirements([...$minimal, $key])];
        }
        $sets['demo'] = [$this->withRequirements([...$minimal, ...$demo])];
        $sets['camino'] = [$this->withRequirements([...$minimal, ...$camino])];
        $sets['all'] = [$all];
        $settings = [
            'hidePagesIfNotTranslatedByDefault' => ['FE' => ['hidePagesIfNotTranslatedByDefault' => true]],
            'other password policies' => ['BE' => ['passwordPolicy' => 'mine'], 'FE' => ['passwordPolicy' => '']],
            'no password policies' => ['BE' => ['passwordPolicy' => null], 'FE' => ['passwordPolicy' => null]],
            'offlineMode' => ['EXTENSIONS' => ['extensionmanager' => ['offlineMode' => '1']]],
            'file extensions' => ['GFX' => ['imagefile_ext' => 'gif, png,,gif'], 'SYS' => ['mediafile_ext' => 'mp4']],
            'drivers' => ['SYS' => ['fal' => ['registeredDrivers' => [
                'Local' => ['label' => ''],
                'Other' => ['class' => \TYPO3\CMS\Core\Resource\Driver\LocalDriver::class, 'shortName' => 'x', 'label' => 'Other'],
            ]]]],
        ];
        foreach ($settings as $name => $conf) {
            $sets[$name] = [$all, $conf];
        }
        $sets['time zone'] = [$all, [], 'Etc/GMT-2'];
        return $sets;
    }

    /**
     * The extensions with those their composer.json requires, in loading order.
     */
    protected function withRequirements(array $keys): array
    {
        $packages = $this->packages();
        $names = [];
        foreach ($packages as $key => $package) {
            $names[$package->getValueFromComposerManifest('name')] = $key;
        }
        $result = [];
        while ($keys !== []) {
            $key = array_shift($keys);
            if (isset($result[$key])) {
                continue;
            }
            $result[$key] = true;
            foreach ($packages[$key]->getValueFromComposerManifest('require') ?? [] as $name => $_) {
                if (isset($names[$name])) {
                    $keys[] = $names[$name];
                }
            }
        }
        return array_keys(array_intersect_key($packages, $result));
    }

    /**
     * A package manager with only these extensions.
     */
    protected function packageManager(array $keys): PackageManager
    {
        $packages = array_intersect_key($this->packages(), array_flip($keys));
        $packageManager = clone $this->get(PackageManager::class);
        \Closure::bind(function () use ($packages): void {
            $this->packages = $packages;
            $this->activePackages = $packages;
            $this->packageStatesConfiguration['packages'] = array_intersect_key($this->packageStatesConfiguration['packages'], $packages);
            $this->composerNameToPackageKeyMap = array_intersect($this->composerNameToPackageKeyMap, array_keys($packages));
            unset($this->packagePathMatchRegex);
        }, $packageManager, PackageManager::class)();
        return $packageManager;
    }

    /**
     * The steps of `Bootstrap::init()`, with the extension configuration as the install tool and the
     * first access write it.
     */
    protected function load(array $keys, array $settings, string $additional): array
    {
        $directory = dirname((new ConfigurationManager())->getSystemConfigurationFileLocation());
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
    protected function store(mixed $part): string
    {
        $hash = substr(md5(serialize($part)), 0, 12);
        $this->parts[$hash] = $part;
        return $hash;
    }

    /**
     * The event listeners of the container: event, class and method, sorted.
     */
    protected function listeners(string $namespace): array
    {
        $result = [];
        foreach ($this->get(ListenerProvider::class)->getAllListenerDefinitions() as $event => $listeners) {
            foreach ($listeners as $listener) {
                $class = class_exists($listener['service']) ? $listener['service'] : $this->get($listener['service'])::class;
                if (str_starts_with($class, $namespace)) {
                    $result[] = $event . ' ' . $class . '::' . ($listener['method'] ?? '__invoke');
                }
            }
        }
        sort($result);
        return $result;
    }

    /**
     * The groups the extension changes.
     */
    protected function changed(array $conf, array $without): array
    {
        return array_filter($conf, static fn(mixed $value, string $group): bool => $value !== ($without[$group] ?? null), ARRAY_FILTER_USE_BOTH);
    }

    /**
     * The final TCA of some tables.
     */
    protected function tca(array $keys, array $confVars, array $tables): array
    {
        $GLOBALS['TYPO3_CONF_VARS'] = $confVars;
        $packageManager = $this->packageManager($keys);
        $original = $this->get(PackageManager::class);
        ExtensionManagementUtility::setPackageManager($packageManager);
        // Its TCA is outdated on purpose
        set_error_handler(static fn(int $level): bool => $level === E_USER_DEPRECATED);
        try {
            $dispatcher = $this->createStub(EventDispatcherInterface::class);
            $dispatcher->method('dispatch')->willReturnArgument(0);
            $tca = (new TcaFactory($packageManager, $dispatcher, $this->createStub(PhpFrontend::class)))->create();
        } finally {
            restore_error_handler();
            ExtensionManagementUtility::setPackageManager($original);
        }
        array_walk_recursive($tca, static function (mixed &$value): void {
            $value = $value instanceof \BackedEnum ? $value->value : $value;
        });
        return array_intersect_key($tca, array_flip($tables));
    }
}
